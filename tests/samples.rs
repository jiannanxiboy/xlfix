#![cfg(feature = "sample-tests")]

use anyhow::Result;
use std::path::Path;
use xlfix::{Goal, Plan, Policy, Scope, diagnose, diagnose_for, prepare_for};

#[test]
fn cached_sheets_obey_action_selection() -> Result<()> {
    use std::cell::RefCell;
    use std::fs::File;
    use zip::ZipArchive;
    let dir = tempfile::tempdir()?;
    let src = Path::new("sample/workbook15.xlsx");
    let out = dir.path().join("selected.xlsx");
    let a = prepare_for(src, Scope::Optimize, &|_| {})?;
    let mut plan = a.report.plan(Scope::Optimize);
    plan.actions.retain(|a| a.rule == "blank-styles");
    assert_eq!(plan.actions.len(), 2);
    let skipped = plan.actions.remove(0).object;
    let reused = RefCell::new(Vec::new());
    a.execute(&plan, &out, &|e| {
        assert_ne!(e.stage, "blank-write");
        if e.stage == "reuse-blanks" {
            reused.borrow_mut().push(e.object.to_owned());
        }
    })?;
    let retained = plan
        .actions
        .iter()
        .find(|x| x.rule == "blank-styles")
        .unwrap();
    assert_eq!(reused.into_inner(), std::slice::from_ref(&retained.object));
    let mut before = ZipArchive::new(File::open(src)?)?;
    let mut after = ZipArchive::new(File::open(&out)?)?;
    {
        let path = skipped;
        assert_eq!(
            before.by_name(&path)?.crc32(),
            after.by_name(&path)?.crc32()
        );
    }
    assert_ne!(
        before.by_name(&retained.object)?.crc32(),
        after.by_name(&retained.object)?.crc32()
    );
    // A diagnosis without preparation exercises the same write path as a
    // discarded cache. Both must produce the exact same selected archive.
    let fallback = dir.path().join("streamed.xlsx");
    let streamed = std::cell::Cell::new(false);
    diagnose(src, &|_| {})?.execute(&plan, &fallback, &|e| {
        if e.stage == "blank-write" {
            assert_eq!(e.object, retained.object);
            streamed.set(true);
        }
    })?;
    assert!(streamed.get());
    let digest = |path: &Path| -> Result<_> {
        let mut h = blake3::Hasher::new();
        h.update_reader(File::open(path)?)?;
        Ok(h.finalize())
    };
    assert_eq!(digest(&out)?, digest(&fallback)?);
    Ok(())
}

#[test]
fn scoped_diagnosis_preserves_recovery_actions_and_rejects_higher_scopes() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let src = Path::new("sample/workbook3.xlsx");
    let full = diagnose(src, &|_| {})?;
    {
        let scope = Scope::Repair;
        let scoped = diagnose_for(src, scope, &|_| {})?;
        assert_eq!(scoped.report.findings, full.report.plan(scope).actions);
        assert!(scoped.report.metrics.contains_key("named_styles"));
        let recovery = Policy::new(scope, [Goal::Recovery]);
        assert_eq!(
            scoped.report.plan(recovery.clone()),
            full.report.plan(recovery)
        );
    }
    let src = Path::new("sample/workbook8.xlsx");
    {
        let scope = Scope::Repair;
        let scoped = diagnose_for(src, scope, &|e| {
            assert!(!matches!(
                e.stage,
                "inspect" | "references" | "link-cache" | "scan"
            ));
        })?;
        assert!(scoped.report.findings.is_empty());
        let higher = scoped.report.plan(Scope::Optimize);
        let out = dir.path().join("unexpected.xlsx");
        assert!(scoped.execute(&higher, &out, &|_| {}).is_err());
        assert!(!out.exists());
    }
    Ok(())
}

#[test]
fn cli_apply_uses_the_selected_scope() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let src = "sample/workbook8.xlsx";
    let plan = dir.path().join("plan.json");
    let out = dir.path().join("output.xlsx");
    let cli = || std::process::Command::new(env!("CARGO_BIN_EXE_xlfix"));
    let p = cli()
        .args(["plan", src, "repair", "--goals", "recovery"])
        .output()?;
    assert!(p.status.success());
    std::fs::write(&plan, &p.stdout)?;
    let applied = cli().args(["apply", src]).arg(&plan).arg(&out).output()?;
    assert!(applied.status.success());
    assert_eq!(applied.stdout, p.stdout);
    for (executing, result) in [(false, p), (true, applied)] {
        let mut stages = Vec::new();
        for line in std::str::from_utf8(&result.stderr)?.lines() {
            let event: serde_json::Value = serde_json::from_str(line)?;
            assert_ne!(event["stage"], "scan");
            assert_ne!(event["stage"], "references");
            assert!(event["completed"].as_u64().unwrap() <= event["total"].as_u64().unwrap());
            stages.push(event["stage"].as_str().unwrap().to_owned());
        }
        stages.dedup();
        assert_eq!(stages.iter().any(|v| v == "recheck"), executing);
        if executing {
            assert_eq!(
                &stages[stages.len() - 5..],
                ["recheck", "copy", "sync", "publish", "done"]
            );
        }
    }
    assert_eq!(std::fs::metadata(src)?.len(), std::fs::metadata(out)?.len());
    Ok(())
}

#[test]
fn recovery_repairs_are_repeatable() -> Result<()> {
    let dir = tempfile::tempdir()?;
    for id in [1, 2, 3, 4, 5, 6, 9, 12] {
        let ext = if [5, 12].contains(&id) { "xls" } else { "xlsx" };
        let name = format!("workbook{id}.{ext}");
        let a = diagnose(&Path::new("sample").join(&name), &|_| {})?;
        let p = a.report.plan(Policy::new(Scope::Repair, [Goal::Recovery]));
        assert!(!p.actions.is_empty());
        let out = dir.path().join(name);
        a.execute(&p, &out, &|_| {})?;
        let repaired = diagnose(&out, &|_| {})?;
        assert!(
            repaired
                .report
                .plan(Policy::new(Scope::Repair, [Goal::Recovery]))
                .actions
                .is_empty(),
            "{id}"
        );
        if id == 5 {
            assert_eq!(repaired.report.metrics["formulas"], 13000);
            assert_eq!(repaired.report.metrics["numbers"], 3120)
        }
        if id == 12 {
            assert_eq!(repaired.report.metrics["label_sst"], 7989)
        }
    }
    Ok(())
}
#[test]
fn plan_validation_and_selection() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let out = dir.path().join("result.xlsx");
    let src = Path::new("sample/workbook3.xlsx");
    let scan = || diagnose(src, &|_| {});
    let a = scan()?;
    let mut p: Plan = serde_json::from_slice(&serde_json::to_vec(&a.report.plan(Scope::Repair))?)?;
    assert!(p.actions.iter().any(|x| x.rule == "normal"));
    p.actions.retain(|x| x.rule != "normal");
    assert_eq!(
        p.actions,
        a.report
            .plan(Policy::new(Scope::Repair, [Goal::Recovery]))
            .actions
    );
    let mut forged = p.clone();
    forged.actions[0].count += 1;
    assert!(scan()?.execute(&forged, &out, &|_| {}).is_err());
    assert!(
        diagnose(Path::new("sample/workbook4.xlsx"), &|_| {})?
            .execute(&p, &out, &|_| {})
            .is_err()
    );
    assert!(!out.exists());
    a.execute(&p, &out, &|_| {})?;
    assert!(scan()?.execute(&p, &out, &|_| {}).is_err());
    assert_eq!(
        diagnose(&out, &|_| {})?
            .report
            .plan(Scope::Repair)
            .actions
            .len(),
        1
    );
    Ok(())
}
#[test]
fn optimize_compacts_links_and_trims_but_names_are_optional() -> Result<()> {
    for name in [
        "workbook7",
        "workbook8",
        "workbook10",
        "workbook11",
        "workbook14",
    ] {
        let a = diagnose(Path::new(&format!("sample/{name}.xlsx")), &|e| {
            assert!(e.completed <= e.total)
        })?;
        assert!(a.report.plan(Scope::Repair).actions.is_empty());
        let defaults = a.report.plan(Scope::Optimize);
        assert!(
            defaults
                .actions
                .iter()
                .all(|x| x.scope == Scope::Optimize && x.rule != "dead-names")
        );
        let mut with_names = a
            .report
            .plan_with(Scope::Optimize, |f| f.rule == "dead-names");
        assert_eq!(with_names.actions.pop().unwrap().rule, "dead-names");
        assert_eq!(with_names, defaults);
        let removed: usize = defaults
            .actions
            .iter()
            .filter(|a| a.rule == "compact-links")
            .map(|a| a.count)
            .sum();
        assert_eq!(
            removed,
            match name {
                "workbook8" | "workbook14" => 49171,
                "workbook11" => 29052,
                _ => 0,
            }
        );
        let n: usize = defaults
            .actions
            .iter()
            .filter(|x| x.rule == "blank-styles")
            .map(|x| x.count)
            .sum();
        assert_eq!(
            n,
            if matches!(name, "workbook8" | "workbook14") {
                48_111_001
            } else {
                0
            },
            "{name}"
        );
    }
    Ok(())
}

#[test]
fn default_scans_only_apply_matching_layouts() -> Result<()> {
    for id in [13, 15] {
        let path = format!("sample/workbook{id}.xlsx");
        let a = prepare_for(Path::new(&path), Scope::Optimize, &|e| {
            assert_ne!(e.stage, "blank-write");
            if id == 13 {
                assert_ne!(e.stage, "scan");
            }
        })?;
        let plan = a.report.plan(Scope::Optimize);
        if id == 13 {
            assert!(plan.actions.is_empty());
        } else {
            assert_eq!(plan.actions.len(), 4);
            assert!(plan.actions[..2].iter().all(|a| a.rule == "blank-styles"));
            for (action, (index, count)) in plan.actions[2..].iter().zip([(29, 539), (42, 551)]) {
                assert_eq!(action.rule, "compact-links");
                assert_eq!(
                    action.object,
                    format!("xl/externalLinks/externalLink{index}.xml")
                );
                assert_eq!(action.count, count);
            }
        }
    }
    Ok(())
}

#[test]
fn damaged_biff_preserves_swapped_operands_and_cached_value() -> Result<()> {
    use std::io::Read;
    let dir = tempfile::tempdir()?;
    let src = dir.path().join("variant.xls");
    let out = dir.path().join("result.xls");
    let mut bytes = std::fs::read("sample/workbook5.xls")?;
    let addition = [0x1e, 1, 0, 0x1e, 2, 0, 3];
    let pos = bytes
        .windows(addition.len())
        .position(|b| b == addition)
        .unwrap();
    bytes.swap(pos + 1, pos + 4);
    let mut expected = bytes[pos - 22..pos + 7].to_vec();
    expected[4..6].copy_from_slice(&16u16.to_le_bytes());
    std::fs::write(&src, &bytes)?;
    let a = diagnose_for(&src, Scope::Repair, &|_| {})?;
    let plan = a.report.plan(Scope::Repair);
    assert_eq!(plan.actions[0].rule, "rebuild-biff");
    a.execute(&plan, &out, &|_| {})?;
    let mut stream = Vec::new();
    cfb::open(&out)?
        .open_stream("Workbook")?
        .read_to_end(&mut stream)?;
    assert_eq!(
        stream
            .windows(expected.len())
            .filter(|b| *b == expected)
            .count(),
        1
    );
    bytes[pos] = 0x23;
    std::fs::write(&src, &bytes)?;
    assert!(diagnose_for(&src, Scope::Repair, &|_| {}).is_err());
    Ok(())
}
