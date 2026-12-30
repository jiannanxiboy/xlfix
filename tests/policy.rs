#![cfg(feature = "sample-tests")]

use anyhow::Result;
use std::{
    fs::{self, File},
    path::Path,
    process::Command,
};
use xlfix::{Goal, Plan, Policy, Scope, diagnose, diagnose_for};
use zip::ZipArchive;

const STYLES: &str = "sample/workbook3.xlsx";
const VIEWS: &str = "sample/workbook12.xls";
fn cli() -> Command {
    Command::new(env!("CARGO_BIN_EXE_xlfix"))
}

#[test]
fn goals_are_a_union_with_recovery_and_never_expand_scope() -> Result<()> {
    use Goal::*;
    let a = diagnose(Path::new("sample/workbook8.xlsx"), &|_| {})?;
    let size = a
        .report
        .plan_with(Policy::new(Scope::Optimize, [Size]), |_| true);
    assert_eq!(size.policy.goals, [Recovery, Size].into());
    let mut both = a.report.plan_with(
        Policy::new(Scope::Optimize, [Startup, Size, Startup]),
        |_| true,
    );
    assert_eq!(
        both.actions
            .iter()
            .filter(|f| f.rule == "unused-names")
            .count(),
        1
    );
    both.actions.retain(|f| f.rule != "unused-names");
    assert_eq!(size.actions, both.actions);
    assert_eq!(
        size.actions
            .iter()
            .filter(|f| f.rule == "blank-styles")
            .count(),
        2
    );
    assert!(size.actions.iter().all(|f| f.goals.contains(&Size)));
    let defaults = a.report.plan(Policy::new(Scope::Optimize, [Size]));
    assert!(defaults.actions.iter().any(|f| f.rule == "compact-links"));
    assert!(defaults.actions.iter().any(|f| f.rule == "blank-styles"));
    assert!(!defaults.actions.iter().any(|f| f.rule == "dead-names"));
    assert!(
        a.report
            .plan_with(Policy::new(Scope::Repair, [Size]), |_| true)
            .actions
            .is_empty()
    );
    let a = diagnose(Path::new("sample/workbook15.xlsx"), &|_| {})?;
    let runtime = a.report.plan(Policy::new(Scope::Optimize, [Runtime]));
    assert_eq!(runtime.actions.len(), 2);
    assert!(runtime.actions.iter().all(|f| f.rule == "blank-styles"));
    let views = diagnose(Path::new(VIEWS), &|_| {})?;
    let only = views
        .report
        .plan_with(Policy::new(Scope::Optimize, [Size]), |_| true);
    assert_eq!(only.actions.len(), 1);
    assert_eq!(only.actions[0].rule, "sst-runs");
    Ok(())
}

#[test]
fn revalidation_checks_goals_and_format() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let out = tmp.path().join("bad.xlsx");
    for i in 0..3 {
        let a = diagnose(Path::new(STYLES), &|_| {})?;
        let mut p = a.report.plan(Scope::Repair);
        match i {
            0 => {
                p.policy.goals.remove(&Goal::Style);
            }
            1 => {
                p.policy.goals.remove(&Goal::Recovery);
            }
            _ => p.actions[0].goals.push(Goal::Size),
        }
        assert!(a.execute(&p, &out, &|_| {}).is_err());
        assert!(!out.exists());
    }
    for flags in [
        vec!["--goals", "size", "--include", "normal-view"],
        vec!["--goals", "startup,unknown"],
        vec!["--goals", "size", "--goals", "startup"],
    ] {
        assert!(
            !cli()
                .args(["plan", VIEWS, "optimize"])
                .args(flags)
                .output()?
                .status
                .success()
        );
    }
    assert!(
        serde_json::from_str::<Plan>(r#"{"blake3":"x","level":"repair","actions":[]}"#).is_err()
    );
    Ok(())
}

#[test]
fn repair_and_empty_plans_replay_byte_for_byte() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let plan = tmp.path().join("plan.json");
    let baseline = tmp.path().join("baseline.xlsx");
    let a = diagnose_for(Path::new(STYLES), Scope::Repair, &|_| {})?;
    let p = a.report.plan(Policy::new(Scope::Repair, [Goal::Size]));
    assert!(p.actions.iter().all(|f| f.rule != "normal"));
    assert!(!p.actions.is_empty());
    a.execute(&p, &baseline, &|_| {})?;
    for (i, src) in [Path::new(STYLES), baseline.as_path()]
        .into_iter()
        .enumerate()
    {
        let output = tmp.path().join(format!("{i}.xlsx"));
        let result = cli()
            .arg("plan")
            .arg(src)
            .args(["repair", "--goals", "size"])
            .output()?;
        assert!(result.status.success());
        let parsed: Plan = serde_json::from_slice(&result.stdout)?;
        assert_eq!(parsed.actions.is_empty(), i == 1);
        fs::write(&plan, &result.stdout)?;
        let applied = cli()
            .arg("apply")
            .arg(src)
            .arg(&plan)
            .arg(&output)
            .output()?;
        assert!(applied.status.success());
        assert_eq!(applied.stdout, result.stdout);
        assert_eq!(fs::read(&baseline)?, fs::read(&output)?);
    }
    Ok(())
}

#[test]
fn cli_uses_commands_as_scopes_and_replays_only_selected_tails() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let out = tmp.path().join("repair.xlsx");
    let repaired = cli().args(["repair", STYLES]).arg(&out).output()?;
    let planned = cli().args(["plan", STYLES, "repair"]).output()?;
    assert!(repaired.status.success() && planned.status.success());
    assert_eq!(repaired.stdout, planned.stdout);
    let p: Plan = serde_json::from_slice(&planned.stdout)?;
    assert_eq!(p.policy.scope, Scope::Repair);
    assert!(p.actions.iter().any(|a| a.rule == "normal"));
    for args in [
        vec!["plan", STYLES, "repair", "--include", "blank-styles"],
        vec![
            "plan",
            STYLES,
            "optimize",
            "--goals",
            "style",
            "--include",
            "blank-styles",
        ],
        vec!["plan", STYLES, "reshape"],
    ] {
        assert!(!cli().args(args).output()?.status.success());
    }

    let src = "sample/workbook15.xlsx";
    let planned = cli()
        .args(["plan", src, "optimize", "--goals", "size"])
        .output()?;
    assert!(planned.status.success());
    let mut p: Plan = serde_json::from_slice(&planned.stdout)?;
    assert_eq!(p.policy.scope, Scope::Optimize);
    let tails: Vec<_> = p
        .actions
        .iter()
        .filter(|a| a.rule == "blank-styles")
        .map(|a| a.object.clone())
        .collect();
    assert_eq!(tails.len(), 2);
    p.actions.retain(|a| a.object != tails[0]);
    let plan = tmp.path().join("plan.json");
    fs::write(&plan, serde_json::to_vec(&p)?)?;
    let selected = tmp.path().join("selected.xlsx");
    let result = cli()
        .args(["apply", src])
        .arg(&plan)
        .arg(&selected)
        .output()?;
    assert!(result.status.success());
    assert_eq!(serde_json::from_slice::<Plan>(&result.stdout)?, p);
    let mut before = ZipArchive::new(File::open(src)?)?;
    let mut after = ZipArchive::new(File::open(selected)?)?;
    assert_eq!(
        before.by_name(&tails[0])?.crc32(),
        after.by_name(&tails[0])?.crc32()
    );
    assert_ne!(
        before.by_name(&tails[1])?.crc32(),
        after.by_name(&tails[1])?.crc32()
    );
    Ok(())
}
