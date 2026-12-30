#![cfg(feature = "sample-tests")]

use anyhow::Result;
use std::{
    fs,
    io::{Read, Seek, SeekFrom, Write},
    path::Path,
    process::Command,
};
use xlfix::{Plan, Scope, diagnose, diagnose_for};

const FILE: &str = "sample/workbook12.xls";
const SHEETS: [usize; 6] = [4, 5, 6, 8, 9, 23];

fn records(data: &[u8], id: u16) -> Vec<usize> {
    let mut offsets = Vec::new();
    let mut pos = 0;
    while pos < data.len() {
        let read = |i| u16::from_le_bytes([data[i], data[i + 1]]);
        if read(pos) == id {
            offsets.push(pos + 4);
        }
        pos += 4 + read(pos + 2) as usize;
    }
    offsets
}

fn workbook(path: &Path) -> Result<Vec<u8>> {
    let mut buf = Vec::new();
    cfb::open(path)?
        .open_stream("Workbook")?
        .read_to_end(&mut buf)?;
    Ok(buf)
}

#[test]
fn view_changes_are_optional_and_independent_of_sst() -> Result<()> {
    let src = Path::new(FILE);
    let a = diagnose(src, &|_| {})?;
    let dir = tempfile::tempdir()?;
    let base = dir.path().join("base.xls");
    assert_eq!(
        a.report
            .optional
            .iter()
            .map(|v| v.object.clone())
            .collect::<Vec<_>>(),
        SHEETS.map(|i| format!("Workbook/Sheet{i}/Window2"))
    );
    for scope in [Scope::Repair, Scope::Optimize] {
        let plan = a.report.plan(scope);
        assert_eq!(plan.actions.len(), 1);
        assert_eq!(plan.actions[0].rule, "sst-runs");
        let scoped = diagnose_for(src, scope, &|_| {})?;
        assert_eq!(
            scoped.report.optional.len(),
            if scope >= Scope::Optimize { 6 } else { 0 }
        );
        assert_eq!(
            scoped.report.plan_with(scope, |_| true),
            a.report.plan_with(scope, |_| true)
        );
    }
    let plan = a.report.plan(Scope::Optimize);
    a.execute(&plan, &base, &|_| {})?;

    // Even if the user removes a necessary repair, never silently add it back.
    for input in [src, base.as_path()] {
        let a = diagnose(input, &|_| {})?;
        let mut p = a
            .report
            .plan_with(Scope::Optimize, |f| f.object == "Workbook/Sheet9/Window2");
        p.actions.retain(|f| f.rule == "normal-view");
        assert_eq!(p.actions.len(), 1);
        let out = dir
            .path()
            .join(if input == src { "raw.xls" } else { "one.xls" });
        a.execute(&p, &out, &|e| assert_ne!(e.stage, "patch"))?;
        let mut expected = workbook(input)?;
        let views = records(&expected, 0x23e);
        expected[views[8] + 1] ^= 8;
        assert_eq!(workbook(&out)?, expected);
        let after = diagnose(&out, &|_| {})?;
        assert_eq!(after.report.optional.len(), 5);
        assert_eq!(after.report.findings.is_empty(), input == base);
    }

    let invalid = dir.path().join("invalid.xls");
    let valid = diagnose(src, &|_| {})?
        .report
        .plan_with(Scope::Optimize, |_| true);
    for changes in 0..3 {
        let mut p = valid.clone();
        match changes {
            0 => p.policy.scope = Scope::Repair,
            1 => p.actions[1].object = "Workbook/Sheet3/Window2".into(),
            _ => p.actions.push(p.actions[1].clone()),
        }
        assert!(
            diagnose(src, &|_| {})?
                .execute(&p, &invalid, &|_| {})
                .is_err()
        );
        assert!(!invalid.exists());
    }
    Ok(())
}

#[test]
fn normal_view_cli_replays_only_requested_bits() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let cli = || Command::new(env!("CARGO_BIN_EXE_xlfix"));
    let p = cli()
        .args(["plan", FILE, "optimize", "--include", "normal-view"])
        .output()?;
    assert!(p.status.success());
    let plan: Plan = serde_json::from_slice(&p.stdout)?;
    assert_eq!(plan.actions.len(), 7);
    let selected = dir.path().join("selected.json");
    fs::write(&selected, &p.stdout)?;
    let out = dir.path().join("out.xls");
    let log = cli()
        .args(["apply", FILE])
        .arg(&selected)
        .arg(&out)
        .output()?;
    assert!(log.status.success());
    assert_eq!(log.stdout, p.stdout);
    let mut n = 0;
    for line in std::str::from_utf8(&log.stderr)?.lines() {
        let e: serde_json::Value = serde_json::from_str(line)?;
        if e["stage"] == "normal-view" {
            n += 1;
            assert_eq!(e["object"], plan.actions[n].object);
            assert_eq!(e["completed"], n);
            assert_eq!(e["total"], 6);
            assert_eq!(e["unit"], "sheets");
        }
    }
    assert_eq!(n, 6);
    let base = dir.path().join("default.xls");
    let opt = dir.path().join("opt.xls");
    assert!(
        cli()
            .args(["optimize", FILE])
            .arg(&base)
            .output()?
            .status
            .success()
    );
    assert!(
        cli()
            .args(["optimize", FILE])
            .arg(&opt)
            .args(["--include", "normal-view"])
            .output()?
            .status
            .success()
    );
    let bytes = fs::read(&out)?;
    assert_eq!(fs::read(&opt)?, bytes);
    let unmodified = fs::read(&base)?;
    assert_eq!(bytes.len(), unmodified.len());
    assert_eq!(
        bytes
            .iter()
            .zip(unmodified)
            .filter_map(|(x, y)| (*x != y).then_some(*x ^ y))
            .collect::<Vec<_>>(),
        [8; 6]
    );
    let mut expected = workbook(&base)?;
    let views = records(&expected, 0x23e);
    for i in SHEETS {
        expected[views[i - 1] + 1] ^= 8;
    }
    assert_eq!(workbook(&out)?, expected);
    assert!(
        diagnose(&out, &|_| {})?
            .report
            .plan_with(Scope::Optimize, |_| true)
            .actions
            .is_empty()
    );
    for (scope, rule) in [("repair", "normal-view"), ("optimize", "typo")] {
        assert!(
            !cli()
                .args(["plan", FILE, scope, "--include", rule])
                .output()?
                .status
                .success()
        );
    }
    Ok(())
}

#[test]
fn ambiguous_views_leave_original_repairs_available() -> Result<()> {
    let data = workbook(Path::new(FILE))?;
    let window = records(&data, 0x3d)[0];
    let views = records(&data, 0x23e);
    let tabs = records(&data, 0x85);
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("guard.xls");
    let source = fs::read(FILE)?;
    // Change one field on copies of the real sample. A late mismatch must
    // also discard the earlier candidates, without losing the recovery action.
    for (pos, mask, remaining) in [
        (window + 10, 1, 0),
        (window + 14, 3, 0),
        (views[22] + 1, 2, 0),
        (tabs[22], 1, 0),
        (tabs[3] + 4, 1, 5),
        (tabs[3] + 5, 2, 0),
    ] {
        fs::write(&path, &source)?;
        {
            let mut ole = cfb::open_rw(&path)?;
            let mut stream = ole.open_stream("Workbook")?;
            stream.seek(SeekFrom::Start(pos as u64))?;
            stream.write_all(&[data[pos] ^ mask])?;
            stream.flush()?;
        }
        let r = diagnose(&path, &|_| {})?.report;
        assert_eq!(r.optional.len(), remaining);
        assert_eq!(r.findings[0].rule, "sst-runs");
    }
    Ok(())
}
