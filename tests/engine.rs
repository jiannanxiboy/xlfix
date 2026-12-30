mod common;

use anyhow::Result;
use common::fixture;
use std::fs;
use xlfix::{Goal, Plan, Policy, Scope, diagnose_for};

#[test]
fn goals_keep_recovery_repairs_and_partial_plans_replay() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let src = tmp.path().join("input.xlsx");
    let out = tmp.path().join("output.xlsx");
    fixture(
        &src,
        r#"<definedName name="Bad">#REF!A1</definedName>"#,
        "<f>=1</f>",
        0,
    )?;
    let a = diagnose_for(&src, Scope::Repair, &|_| {})?;
    let mut plan = a.report.plan(Policy::new(Scope::Repair, [Goal::Size]));
    assert_eq!(plan.policy.goals, [Goal::Recovery, Goal::Size].into());
    assert_eq!(plan.actions.len(), 2);
    plan.actions.retain(|item| item.rule == "formula");
    assert_eq!(plan.actions.len(), 1);
    let replay: Plan = serde_json::from_slice(&serde_json::to_vec(&plan)?)?;
    a.execute(&replay, &out, &|_| {})?;
    let next = diagnose_for(&out, Scope::Repair, &|_| {})?;
    assert_eq!(next.report.findings.len(), 1);
    assert_eq!(next.report.findings[0].rule, "name-ref");
    Ok(())
}

#[test]
fn invalid_plans_never_publish_or_overwrite() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let src = tmp.path().join("input.xlsx");
    let out = tmp.path().join("output.xlsx");
    fixture(
        &src,
        r#"<definedName name="Bad">#REF!A1</definedName>"#,
        "",
        0,
    )?;
    let analyze = || diagnose_for(&src, Scope::Repair, &|_| {});
    let valid = analyze()?.report.plan(Scope::Repair);
    let mut duplicate = valid.clone();
    duplicate.actions.push(valid.actions[0].clone());
    let mut tampered = valid.clone();
    tampered.blake3.clear();
    let mut expanded = valid.clone();
    expanded.policy.scope = Scope::Optimize;
    for plan in [duplicate, tampered, expanded] {
        assert!(analyze()?.execute(&plan, &out, &|_| {}).is_err());
        assert!(!out.exists());
    }
    fs::write(&out, b"original")?;
    assert!(analyze()?.execute(&valid, &out, &|_| {}).is_err());
    assert_eq!(fs::read(&out)?, b"original");
    Ok(())
}

#[test]
fn saved_goal_names_migrate_without_becoming_valid_new_selections() -> Result<()> {
    use serde_json::json;
    let saved = json!({
        "blake3": "input",
        "policy": {"scope": "optimize", "goals": ["open", "style", "load", "runtime", "size"]},
        "actions": [{
            "rule": "compact-links", "scope": "optimize", "goals": ["load", "size"],
            "object": "open", "count": 1, "effect": "load"
        }]
    });
    let plan: Plan = serde_json::from_value(saved.clone())?;
    let mut expected = saved;
    expected["policy"]["goals"] = json!(["recovery", "startup", "style", "runtime", "size"]);
    expected["actions"][0]["goals"] = json!(["startup", "size"]);
    assert_eq!(serde_json::to_value(plan)?, expected);
    for invalid in ["open", "load", "Recovery", "Startup", "unknown"] {
        let opts = json!({"scope": "optimize", "goals": [invalid]});
        assert!(serde_json::from_value::<xlfix::Options>(opts).is_err());
    }
    Ok(())
}

#[test]
fn empty_plan_copies_bytes_and_invalid_inputs_fail() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let src = tmp.path().join("input.xlsx");
    let out = tmp.path().join("output.xlsx");
    for invalid in [&b"PK\x03\x04"[..], b"bad", b"unknown"] {
        fs::write(&src, invalid)?;
        assert!(diagnose_for(&src, Scope::Repair, &|_| {}).is_err());
    }
    fixture(&src, "", "", 0)?;
    let a = diagnose_for(&src, Scope::Repair, &|_| {})?;
    let plan = a.report.plan(Scope::Repair);
    assert!(plan.actions.is_empty());
    a.execute(&plan, &out, &|_| {})?;
    assert_eq!(fs::read(src)?, fs::read(out)?);
    Ok(())
}

#[test]
fn help_and_policy_agree_on_optional_rules() -> Result<()> {
    use Goal::*;
    use std::process::Command;
    let cli = || Command::new(env!("CARGO_BIN_EXE_xlfix"));
    let help = cli().arg("--help").output()?;
    assert!(help.status.success());
    let help = String::from_utf8(help.stdout)?;
    assert!(help.contains("--goals recovery,startup,style,runtime,size]"));
    let options = help
        .split_once("--include ")
        .unwrap()
        .1
        .split_once(']')
        .unwrap()
        .0;
    let advertised: Vec<_> = options.split(',').collect();
    let expected: [(&str, &[Goal]); 3] = [
        ("dead-names", &[Startup, Size]),
        ("unused-names", &[Startup]),
        ("normal-view", &[Startup]),
    ];
    assert_eq!(advertised, expected.map(|(id, _)| id));
    let defaults: [(&str, &[Goal]); 2] = [
        ("blank-styles", &[Startup, Runtime, Size]),
        ("compact-links", &[Startup, Size]),
    ];
    let tmp = tempfile::tempdir()?;
    let src = tmp.path().join("input.xlsx");
    fixture(&src, "", "", 0)?;
    for (id, goals) in expected.into_iter().chain(defaults).chain([
        ("unknown", &[][..]),
        ("tail", &[][..]),
        ("column-style", &[][..]),
    ]) {
        assert!(!Policy::from(Scope::Repair).allows_optional(id));
        for goal in Goal::ALL {
            let allowed = goals.contains(&goal);
            let policy = Policy::new(Scope::Optimize, [goal]);
            assert_eq!(
                policy.allows_optional(id),
                allowed && advertised.contains(&id)
            );
            assert_eq!(
                policy.default_optimization(id),
                allowed && !advertised.contains(&id)
            );
            let result = cli()
                .arg("plan")
                .arg(&src)
                .args(["optimize", "--include", id, "--goals"])
                .arg(serde_json::to_value(goal)?.as_str().unwrap())
                .output()?;
            assert_eq!(result.status.success(), allowed, "{id} {goal:?}");
        }
    }
    Ok(())
}
