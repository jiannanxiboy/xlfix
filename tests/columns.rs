#![cfg(feature = "sample-tests")]

use anyhow::Result;
use std::{cell::Cell, fs::File, io::Read, path::Path, process::Command};
use xlfix::{DeadNames, Plan, Policy, Scope, diagnose, prepare_for};
use zip::ZipArchive;

const INPUT: &str = "sample/workbook15.xlsx";
const SHEET: &str = "xl/worksheets/sheet5.xml";
const NARROW: &str = "xl/worksheets/sheet12.xml";
const RULE: &str = "blank-styles";

#[test]
fn default_columns_preserve_the_business_cells_and_boundaries() -> Result<()> {
    let src = Path::new(INPUT);
    let tmp = tempfile::tempdir()?;
    let out = tmp.path().join("columns.xlsx");
    let scanned = Cell::new(0);
    let a = diagnose(src, &|e| {
        if e.stage == "blank-scan" && e.object == SHEET {
            assert_eq!(e.object, SHEET);
            assert!(e.completed > scanned.replace(e.completed) && e.completed <= e.total);
        }
    })?;
    assert_eq!(scanned.get(), 406_979_383);
    assert_eq!(a.report.findings[0].rule, RULE);
    assert_eq!(a.report.optional.len(), 2);
    let optional = a
        .report
        .plan_with(Scope::Optimize, |f| f.rule == "unused-names");
    assert_eq!(optional.actions.last().unwrap().count, 3011 - 2453);
    for (mode, count) in [
        (DeadNames::Default, 2453),
        (DeadNames::Small, 2453),
        (DeadNames::Single, 2497),
        (DeadNames::All, 2497),
    ] {
        let mut policy = Policy::from(Scope::Optimize);
        policy.dead_names = mode;
        let combined = a.report.plan_with(policy.clone(), |_| true);
        assert_eq!(combined.actions.len(), 6);
        assert_eq!(combined.actions.last().unwrap().count, 3011 - count);
        let plan = a.report.plan_with(policy, |f| f.rule == "dead-names");
        assert_eq!(plan.actions.len(), 5);
        assert_eq!(plan.actions.last().unwrap().rule, "dead-names");
        assert_eq!(plan.actions.last().unwrap().count, count);
    }
    assert!(
        a.report
            .plan_with(Scope::Repair, |_| true)
            .actions
            .is_empty()
    );
    let mut plan = a.report.plan(Scope::Optimize);
    // Exercise the column edits in isolation and keep the byte comparison
    // of every other member, including both newly eligible link caches.
    plan.actions.retain(|f| f.rule == RULE);
    assert_eq!(plan.actions.len(), 2);
    assert_eq!(plan.actions[0].object, SHEET);
    assert_eq!(plan.actions[0].count, 15_717_451);
    assert!(plan.actions[0].effect.contains("K2:IS64689"));
    assert_eq!(plan.actions[1].object, NARROW);
    assert_eq!(plan.actions[1].count, 2_089_044);
    assert!(plan.actions[1].effect.contains("G1594:H1046115"));
    let rows = Cell::new(0);
    a.execute(&plan, &out, &|e| {
        if e.stage == "blank-write" && e.object == NARROW {
            assert_eq!((e.unit, e.total), ("bytes", 89_728_137));
            assert!(e.completed >= rows.replace(e.completed) && e.completed <= e.total);
        }
    })?;
    assert_eq!(rows.get(), 89_728_137);

    let mut original = ZipArchive::new(File::open(src)?)?;
    let mut fixed = ZipArchive::new(File::open(&out)?)?;
    assert_eq!(fixed.len(), original.len());
    for i in 0..fixed.len() {
        let before = original.by_index(i)?;
        let after = fixed.by_index(i)?;
        assert_eq!(before.name(), after.name());
        if !matches!(after.name(), SHEET | NARROW) {
            assert_eq!(
                (before.size(), before.crc32()),
                (after.size(), after.crc32())
            );
        }
    }
    let mut xml = String::new();
    fixed.by_name(SHEET)?.read_to_string(&mut xml)?;
    assert_eq!(xml.len(), 16_864_857);
    assert_eq!(xml.matches("<c ").count(), 649_119);
    assert_eq!(xml.matches("<v>").count(), 136);
    assert!(xml.contains(r#"<col min="14" max="256" width="9" style="305"/>"#));
    assert!(xml.contains(r#"<row r="868"><c r="A868" s="1065"/><c r="B868" s="1065"/>"#));
    assert!(xml.contains(r#"<c r="H868" s="1070"/>"#));
    assert!(xml.contains(r#"<c r="J64689" s="1070"/></row><row r="64690" spans="1:253">"#));
    assert!(!xml.contains(r#"r="N868""#));
    assert!(!xml.contains(r#"r="N3""#));
    assert!(xml.contains(r#"<row r="3" s="349" customFormat="1">"#));
    assert!(!xml.contains(r#"r="K868""#));
    assert!(xml.contains(r#"<c r="IS64690" s="1065"/></row></sheetData>"#));
    xml.clear();
    fixed.by_name(NARROW)?.read_to_string(&mut xml)?;
    assert_eq!(xml.len(), 2_170_370);
    assert!(xml.contains(r#"<c r="G1593" s="1065"/><c r="H1593" s="1065"/>"#));
    assert!(!xml.contains(r#"<row r="1594""#));
    assert!(xml.contains(r#"<col min="8" max="8" width="13.75" style="1346""#));
    assert!(xml.contains(r#"<c r="H1046116" s="1065"/></row>"#));
    assert!(
        diagnose(&out, &|_| {})?
            .report
            .findings
            .iter()
            .all(|f| f.rule != RULE)
    );
    Ok(())
}

#[test]
fn default_column_discovery_is_revalidated() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let out = tmp.path().join("result.xlsx");
    let src = Path::new(INPUT);
    let quick = prepare_for(src, Scope::Optimize, &|_| {})?;
    assert_eq!(quick.report.optional.len(), 1);
    assert_eq!(quick.report.optional[0].rule, "dead-names");
    assert_eq!(quick.report.optional[0].count, 2453);
    let cli = || Command::new(env!("CARGO_BIN_EXE_xlfix"));
    assert!(
        !cli()
            .args(["plan", INPUT, "repair", "--include", RULE])
            .output()?
            .status
            .success()
    );
    let selected = cli().args(["plan", INPUT, "optimize"]).output()?;
    assert!(selected.status.success());
    let mut plan: Plan = serde_json::from_slice(&selected.stdout)?;
    assert_eq!(plan.actions.len(), 4);
    assert_eq!(quick.report.plan(Scope::Optimize), plan);
    plan.actions[0].count += 1;
    assert!(quick.execute(&plan, &out, &|_| {}).is_err());
    let path = tmp.path().join("plan.json");
    std::fs::write(&path, serde_json::to_vec(&plan)?)?;
    assert!(
        !cli()
            .args(["apply", INPUT])
            .arg(&path)
            .arg(&out)
            .output()?
            .status
            .success()
    );
    assert!(!out.exists());
    plan.actions.clear();
    std::fs::write(&path, serde_json::to_vec(&plan)?)?;
    let result = cli().args(["apply", INPUT]).arg(&path).arg(&out).output()?;
    assert!(result.status.success());
    assert!(!String::from_utf8_lossy(&result.stderr).contains("blank-scan"));
    let hash = |path: &Path| -> Result<_> {
        Ok(blake3::Hasher::new()
            .update_reader(File::open(path)?)?
            .finalize())
    };
    assert_eq!(hash(src)?, hash(&out)?);
    Ok(())
}

#[test]
fn name_options_can_be_replayed_together_with_columns() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let out = tmp.path().join("combined.xlsx");
    let cli = || Command::new(env!("CARGO_BIN_EXE_xlfix"));
    let result = cli()
        .args([
            "plan",
            INPUT,
            "optimize",
            "--include",
            RULE,
            "--dead-names",
            "all",
        ])
        .output()?;
    assert!(result.status.success());
    let plan: Plan = serde_json::from_slice(&result.stdout)?;
    assert_eq!(plan.actions.len(), 5);
    assert_eq!(plan.policy.dead_names, DeadNames::All);
    let path = tmp.path().join("combined.json");
    std::fs::write(&path, &result.stdout)?;
    let applied = cli().args(["apply", INPUT]).arg(&path).arg(&out).output()?;
    assert!(applied.status.success());
    assert_eq!(result.stdout, applied.stdout);
    let d = diagnose(&out, &|_| {})?.report;
    assert_eq!(d.metrics["defined_names"], 533);
    assert_eq!(d.metrics["ref_errors"], 153);
    assert!(d.findings.is_empty());
    assert_eq!(d.optional.len(), 1);
    assert_eq!(d.optional[0].rule, "unused-names");
    assert_eq!(d.optional[0].count, 514);
    let mut z = ZipArchive::new(File::open(&out)?)?;
    assert_eq!(z.by_name(SHEET)?.size(), 16_864_857);
    for mode in ["single", "small", "all"] {
        assert!(
            !cli()
                .args([
                    "plan",
                    INPUT,
                    "optimize",
                    "--goals",
                    "runtime",
                    "--dead-names",
                    mode
                ])
                .output()?
                .status
                .success()
        );
    }
    Ok(())
}
