mod common;
use anyhow::Result;
use common::fixture;
use std::{
    fs::File,
    io::{Read, Write},
};
use xlfix::{DeadNames, Policy, Scope, diagnose_for};
use zip::{ZipArchive, ZipWriter, write::SimpleFileOptions};

fn broken(name: &str) -> String {
    format!(r#"<definedName name="{name}">#REF!</definedName>"#)
}

#[test]
fn xml_names_references_scopes_and_text_are_distinct() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let src = dir.path().join("scope.xlsx");
    let out = dir.path().join("fixed.xlsx");
    let local = |name: &str, sheet: usize| {
        format!(r#"<definedName localSheetId="{sheet}" name="{name}">#REF!</definedName>"#)
    };
    let removed = [
        "Plain",
        "Cache",
        "Literal",
        "ArrayWord",
        "ProbeKey",
        "旧名称",
        "\\Key",
        "名称甲",
        "Scoped", // sheet1.xml resolves the local definition on the second sheet
    ]
    .map(broken)
    .concat()
        + &local("Scoped", 0)
        + &local("Qualified", 1)
        + &local("限定", 0)
        + r#"<m:definedName hidden='1' name='刪&#38500;'>#R&#69;F!</m:definedName><definedName name="Mix">#REF!,#REF!</definedName>"#;
    let retained = [
        "名称乙",
        "图表名",
        "TableKey",
        "ValidName",
        "LinkKey",
        "PivotKey",
        "ProbeRef",
        "DynamicKey",
        "中",
        "ß",
        "_XLNM.Print_Area",
        "_xlNm.Print_Titles",
        "GlobalName",
        "AliasRef",
    ]
    .map(broken)
    .concat()
        + &local("Scoped", 1)
        + &local("Qualified", 0)
        + &local("限定", 1)
        + &local("Shadow", 1)
        + r#"<definedName name="Shadow">42</definedName><definedName name="Alias">AliasRef</definedName><definedName name="Const">{"ArrayWord"}</definedName>"#;
    let body = r##"<f>Scoped+SheetA!Qualified+'中文 B'!限定+GlobalName+Probe&#82;ef+总ProbeKey</f>
    <f>"Literal"&amp;INDIRECT("Dynamic"&amp;"Key")</f>
    <formula1>ValidName</formula1><cfRule><formula>名称乙</formula></cfRule>
    <hyperlink location="#LinkKey"/><worksheetSource name="PivotKey"/>"##;
    let wb = fixture(&src, &(removed.clone() + &retained), body, 0)?;
    let a = diagnose_for(&src, Scope::Optimize, &|_| {})?;
    let plan = a
        .report
        .plan_with(Scope::Optimize, |f| f.rule == "dead-names");
    assert_eq!(plan.actions.len(), 1);
    assert!(a.report.plan(Scope::Optimize).actions.is_empty());
    assert_eq!(a.report.optional, plan.actions);
    assert_eq!(plan.actions[0].count, 14);
    let metrics = &a.report.metrics;
    assert_eq!(metrics["dead_names_text_only"], 4);
    assert_eq!(metrics["dead_names_conflict"], 1);
    assert_eq!(metrics["dead_names_reserved"], 2);
    assert_eq!(metrics["dead_names_single"], 2);
    assert_eq!(metrics["dead_names_compound"], 1);
    assert_eq!(metrics["dead_names_compound_removed"], 1);
    a.execute(&plan, &out, &|_| {})?;
    let mut actual = String::new();
    ZipArchive::new(File::open(&out)?)?
        .by_name("xl/workbook.xml")?
        .read_to_string(&mut actual)?;
    assert_eq!(actual, wb.replace(&removed, ""));
    assert!(
        diagnose_for(&out, Scope::Optimize, &|_| {})?
            .report
            .optional
            .is_empty()
    );
    Ok(())
}

#[test]
fn compound_errors_need_a_proof_and_no_surviving_users() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let src = tmp.path().join("compound.xlsx");
    let out = tmp.path().join("result.xlsx");
    let remove = r#"<definedName name="合计">SUM(#R&#69;F!,B2)</definedName>
        <definedName name="OuterKey">SUM(#REF!,InnerKey,InnerKey)</definedName>
        <definedName name="InnerKey">#REF!+LeafKey</definedName>
        <definedName name="LeafKey">#REF!</definedName>
        <definedName name="Gone">SheetA!#REF!</definedName>"#;
    let keep = r#"<definedName name="DirectKey">SUM(#REF!,LiveKey)</definedName>
        <definedName name="LiveKey">#REF!</definedName>
        <definedName name="Fallback">IFERROR(#REF!,B2)</definedName>
        <definedName name="UseFallback">IFERROR(Dependency,0)</definedName>
        <definedName name="Dependency">SUM(#REF!,1)</definedName>
        <definedName name="CircularA">#REF!+CircularB</definedName>
        <definedName name="CircularB">#REF!+CircularA</definedName>
        <definedName name="ShadowKey">42</definedName>
        <definedName name="ShadowKey" localSheetId="0">SUM(#REF!,Needed)</definedName>
        <definedName name="Needed">#REF!</definedName>
        <definedName name="GlobalKey">#REF!</definedName>
        <definedName name="GlobalKey" localSheetId="0">#REF!+Protected</definedName>
        <definedName name="Protected">#REF!</definedName>
        <definedName name="中">SUM(#REF!,Separate)</definedName>
        <definedName name="Separate">#REF!</definedName>
        <definedName name="_xlnm.Print_Area">#REF!,#REF!</definedName>
        <definedName name="Special" function="1">SUM(#REF!)</definedName>"#;
    let wb = fixture(
        &src,
        &format!("{remove}{keep}"),
        "<f>DirectKey+GlobalKey</f>",
        10000,
    )?;
    let a = xlfix::diagnose(&src, &|_| {})?;
    assert_eq!(a.report.metrics["dead_names_compound_removed"], 4);
    assert_eq!(a.report.metrics["single_char_names_compound_removed"], 1);
    let plan = a
        .report
        .plan_with(Scope::Optimize, |f| f.rule == "dead-names");
    assert_eq!(plan.actions[0].count, 5);
    assert!(a.report.plan(Scope::Repair).actions.is_empty());
    a.execute(&plan, &out, &|_| {})?;
    let mut actual = String::new();
    ZipArchive::new(File::open(&out)?)?
        .by_name("xl/workbook.xml")?
        .read_to_string(&mut actual)?;
    let expected = remove
        .lines()
        .fold(wb, |xml, line| xml.replace(line.trim(), ""));
    assert!(actual == expected);
    assert!(
        xlfix::diagnose(&out, &|_| {})?
            .report
            .optional
            .iter()
            .all(|f| f.rule != "dead-names")
    );
    Ok(())
}

#[test]
fn regular_names_depend_on_references_not_workbook_size() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let src = dir.path().join("names.xlsx");
    for (expr, pad, removable) in [
        ("1", 0, true),
        ("1", 9999, true),
        ("1", 10000, true),
        ("TargetName", 0, false),
        ("INDIRECT(A1)", 0, false),
        ("INDIRECT(A1)", 10000, false),
        ("INDIRECT(#REF!)", 10000, true),
    ] {
        fixture(&src, &broken("TargetName"), &format!("<f>{expr}</f>"), pad)?;
        let d = diagnose_for(&src, Scope::Optimize, &|_| {})?.report;
        assert_eq!(d.metrics["defined_names"], pad + 1);
        assert_eq!(d.metrics["ref_errors"], 1);
        assert_eq!(d.metrics["dead_names_candidates"], 1);
        assert_eq!(d.metrics["dead_names_scanned"], 1);
        let plan = d.plan_with(Scope::Optimize, |f| f.rule == "dead-names");
        assert_eq!(plan.actions.len(), usize::from(removable), "{expr} {pad}");
        if expr == "INDIRECT(A1)" {
            assert_eq!(d.metrics["dead_names_dynamic"], 1);
        }
        assert!(d.plan(Scope::Optimize).actions.is_empty());
        assert!(d.plan_with(Scope::Repair, |_| true).actions.is_empty());
    }
    fixture(&src, "", "", 10001)?;
    let d = diagnose_for(&src, Scope::Optimize, &|_| {})?.report;
    assert_eq!(d.metrics["dead_names_scanned"], 0);
    Ok(())
}

#[cfg(feature = "sample-tests")]
#[test]
fn sample_names_and_links_are_stable_and_partial_plans_rescan() -> Result<()> {
    let dir = tempfile::tempdir()?;
    use std::path::Path;
    for (id, count, compounds) in [
        (7, 96391, 1810),
        (8, 6822, 182),
        (10, 20657, 305),
        (11, 45175, 1809),
        (14, 6822, 182),
        (15, 2453, 12),
    ] {
        let src = format!("sample/workbook{id}.xlsx");
        let a = diagnose_for(Path::new(&src), Scope::Optimize, &|_| {})?;
        let plan = a
            .report
            .plan_with(Scope::Optimize, |f| f.rule == "dead-names");
        let names = plan
            .actions
            .iter()
            .find(|a| a.rule == "dead-names")
            .unwrap();
        assert_eq!(names.count, count);
        assert_eq!(a.report.metrics["dead_names_compound_removed"], compounds);
        let out = dir.path().join(format!("fixed{id}.xlsx"));
        a.execute(&plan, &out, &|_| {})?;
        let next = diagnose_for(&out, Scope::Optimize, &|_| {})?.report;
        assert!(
            next.plan_with(Scope::Optimize, |f| f.rule == "dead-names")
                .actions
                .is_empty()
        );
        if id != 8 {
            continue;
        }
        for selected in ["dead-names", "compact-links"] {
            let mut partial = plan.clone();
            partial.actions.retain(|a| a.rule == selected);
            let tmp = dir.path().join(format!("{selected}.xlsx"));
            diagnose_for(Path::new(&src), Scope::Optimize, &|_| {})?.execute(
                &partial,
                &tmp,
                &|_| {},
            )?;
            let remaining = diagnose_for(&tmp, Scope::Optimize, &|_| {})?
                .report
                .plan_with(Scope::Optimize, |f| f.rule == "dead-names");
            let mut expected = plan.clone();
            expected.actions.retain(|a| a.rule != selected);
            if selected == "dead-names" {
                // These caches lose their only direct sheet references when
                // the broken names go. With no matching title, skip the cache.
                expected.actions.retain(|a| {
                    ![8, 19, 102, 107, 163]
                        .iter()
                        .any(|id| a.object == format!("xl/externalLinks/externalLink{id}.xml"))
                });
                assert_eq!(
                    expected
                        .actions
                        .iter()
                        .filter(|f| f.rule == "compact-links")
                        .count(),
                    5
                );
            }
            assert_eq!(remaining.actions, expected.actions);
        }
    }
    Ok(())
}

#[test]
fn addresses_calls_and_cross_sheet_lookup_are_not_name_uses() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let src = dir.path().join("small.xlsx");
    let out = dir.path().join("fixed.xlsx");
    let removed = ["AA", "AZ", "XFD", "SUM", "Year", "Siblings", "ValidLocal"]
        .map(broken)
        .concat()
        + r#"<definedName name="Siblings" localSheetId="0">#REF!</definedName>"#;
    let kept = [
        "XFE",
        "AB",
        "AC",
        "AD",
        "AE",
        "AF",
        "AG",
        "DATE",
        "INDEX",
        "ABS",
        "Custom",
        "ValidOther",
        "Repeat",
        "Unsafe",
        "UnknownContext",
        "TargetName",
    ]
    .map(broken)
    .concat()
        + r#"<definedName name="ValidLocal" localSheetId="1">42</definedName>
            <definedName name="ValidOther" localSheetId="0">42</definedName>
            <definedName name="Siblings" localSheetId="1">3</definedName>
            <definedName name="Unsafe" localSheetId="0" function="1">1</definedName>
            <definedName name="Repeat">#REF!</definedName>
            <definedName name="Different">1</definedName>
            <definedName name="Different" localSheetId="1">#REF!</definedName>
            <definedName name="UnknownContext" localSheetId="1">42</definedName>
            <definedName name="Alias">UnknownContext</definedName>"#;
    let body = r#"<f>sum($AA$1,AZ$1048576,'中文 B'!$AZ:$XFD,AA:AZ,Year(A1))</f>
        <f>XFE$1+AB$0+AC$1048577+AD:XFE+AE:TargetName+TargetName:AF+AG</f>
        <f>DATE+SheetA!INDEX(A1)+ABS (A1)+Custom(A1)</f>
        <f>Siblings+ValidLocal+ValidOther</f>"#;
    let wb = fixture(&src, &(removed.clone() + &kept), body, 0)?;
    let a = xlfix::analyze_with(
        &src,
        Scope::Optimize,
        false,
        |id| id == "dead-names",
        &|_| {},
    )?;
    assert!(a.report.plan(Scope::Optimize).actions.is_empty());
    let mut policy = Policy::from(Scope::Optimize);
    policy.dead_names = DeadNames::Small;
    let plan = a.report.plan(policy);
    assert_eq!(plan.actions.len(), 1);
    assert_eq!(plan.actions[0].count, 8);
    assert_eq!(a.report.metrics["dead_names_conflict"], 1);
    a.execute(&plan, &out, &|_| {})?;
    let mut actual = String::new();
    ZipArchive::new(File::open(out)?)?
        .by_name("xl/workbook.xml")?
        .read_to_string(&mut actual)?;
    assert_eq!(actual, wb.replace(&removed, ""));
    Ok(())
}

#[test]
fn optional_ranges_are_independent_and_guarded() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let src = dir.path().join("choices.xlsx");
    let single = broken("中");
    let col = broken("A");
    let normal = broken("Unused");
    let kept = r#"<definedName name="Z">#REF!</definedName>
        <definedName name="Z" localSheetId="0">1</definedName>
        <definedName name="B">#REF!</definedName>
        <definedName name="C">#REF!</definedName>
        <definedName name="R">#REF!</definedName>"#;
    let wb = fixture(
        &src,
        &format!("{single}{normal}{col}{kept}"),
        "<f>A$1+$A:$A+B</f>",
        9992,
    )?;
    for (mode, singles) in [
        (DeadNames::Default, false),
        (DeadNames::Small, false),
        (DeadNames::Single, true),
        (DeadNames::All, true),
    ] {
        let a = xlfix::diagnose(&src, &|_| {})?;
        assert_eq!(a.report.metrics["defined_names"], 10_000);
        assert_eq!(a.report.metrics["single_char_names_referenced"], 1);
        assert_eq!(a.report.metrics["single_char_names_conflict"], 1);
        assert!(a.report.plan(Scope::Optimize).actions.is_empty());
        let mut policy = Policy::from(Scope::Optimize);
        policy.dead_names = mode;
        let select = |f: &xlfix::Finding| f.rule == "dead-names";
        let plan = a.report.plan_with(policy.clone(), select);
        assert_eq!(plan.actions.len(), 1);
        assert_eq!(plan.actions[0].rule, "dead-names");
        assert_eq!(plan.actions[0].count, if singles { 3 } else { 1 });
        let out = dir.path().join(format!("{mode:?}.xlsx"));
        a.execute(&plan, &out, &|_| {})?;
        let mut actual = String::new();
        ZipArchive::new(File::open(&out)?)?
            .by_name("xl/workbook.xml")?
            .read_to_string(&mut actual)?;
        let mut expected = wb.replace(&normal, "");
        if singles {
            expected = expected.replace(&single, "").replace(&col, "");
        }
        assert_eq!(actual, expected);
        let next = xlfix::diagnose(&out, &|_| {})?.report;
        assert!(next.plan_with(policy, select).actions.is_empty());
    }
    let dynamic = dir.path().join("unknown.xlsx");
    fixture(&dynamic, &(single + &normal), "<f>INDIRECT(A1)</f>", 0)?;
    let d = xlfix::diagnose(&dynamic, &|_| {})?.report;
    assert_eq!(d.optional[0].count, 2);
    assert_eq!(d.metrics["unused_names_dynamic"], 1);
    assert_eq!(d.metrics["single_char_names_dynamic"], 1);
    assert_eq!(d.metrics["dead_names_dynamic"], 1);
    Ok(())
}

#[test]
fn unused_names_are_opt_in_and_plan_ranges_are_disjoint() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let src = dir.path().join("unused.xlsx");
    let dead = broken("Gone") + &broken("中");
    let unused = r#"<definedName name="Unclaimed">42</definedName><definedName localSheetId="0" hidden="1" name="空闲区域">SheetA!$B$1:$B$4</definedName>"#;
    let keep = r#"<definedName name="solver_adj">#REF!</definedName>
        <definedName name="ExternalData_6">SheetA!$A$1</definedName>
        <definedName name="_xlnm.Print_Area">SheetA!$A$1</definedName>
        <definedName name="图表名">2</definedName>
        <definedName name="TableKey">2</definedName>
        <definedName name="Nested">2</definedName>
        <definedName name="Caller">Nested+1</definedName>
        <definedName name="Direct">2</definedName>
        <definedName name="DynamicKey">2</definedName>
        <definedName name="SplitName">2</definedName>"#;
    let body = r#"<queryTable name="ExternalData_6"/><f>solver_adj+Caller+Dir&#101;ct+INDIRECT("Dynamic"&amp;"Key")</f><f>Split<![CDATA[Name]]></f>"#;
    let wb = fixture(&src, &format!("{dead}{unused}{keep}"), body, 0)?;
    let quick = diagnose_for(&src, Scope::Optimize, &|_| {})?;
    assert!(!quick.report.metrics.contains_key("unused_names_scanned"));
    for (mode, dead, unused) in [
        (DeadNames::Default, broken("Gone"), broken("中") + unused),
        (DeadNames::All, dead, unused.to_owned()),
    ] {
        for i in 0..4 {
            let a = xlfix::diagnose(&src, &|_| {})?;
            assert!(a.report.plan(Scope::Optimize).actions.is_empty());
            assert!(
                a.report
                    .plan_with(Scope::Repair, |_| true)
                    .actions
                    .is_empty()
            );
            assert_eq!(a.report.optional.len(), 2);
            assert_eq!(a.report.optional[0].rule, "dead-names");
            assert_eq!(a.report.optional[0].count, 1);
            assert_eq!(a.report.optional[1].rule, "unused-names");
            assert_eq!(a.report.optional[1].count, 3);
            assert_eq!(a.report.metrics["unused_names_visible"], 3);
            assert_eq!(a.report.metrics["unused_names_local"], 1);
            let mut policy = Policy::from(Scope::Optimize);
            policy.dead_names = mode;
            let mut plan = a.report.plan_with(policy, |_| true);
            assert_eq!(plan.actions.len(), 2);
            assert_eq!(plan.actions[0].count, dead.matches("<definedName ").count());
            assert_eq!(
                plan.actions[1].count,
                unused.matches("<definedName ").count()
            );
            plan.actions.retain(|f| match f.rule.as_str() {
                "dead-names" => i & 1 != 0,
                "unused-names" => i & 2 != 0,
                _ => panic!("unexpected action"),
            });
            let output = dir.path().join(format!("{mode:?}{i}.xlsx"));
            a.execute(&plan, &output, &|_| {})?;
            let mut actual = String::new();
            ZipArchive::new(File::open(output)?)?
                .by_name("xl/workbook.xml")?
                .read_to_string(&mut actual)?;
            let mut expected = wb.clone();
            if i & 1 != 0 {
                expected = expected.replace(&dead, "");
            }
            if i & 2 != 0 {
                expected = expected.replace(&unused, "");
            }
            assert_eq!(actual, expected);
        }
    }
    Ok(())
}

#[test]
fn unreferenced_data_and_cycles_are_removed_regardless_of_shape() -> Result<()> {
    let unused = r#"<definedName name="孤立" hidden="1">"X42"</definedName>
        <definedName name="编码" hidden="true">"YWJj"</definedName>
        <definedName name="JSON" hidden="1">"{""x"":1}"</definedName>
        <definedName name="Plain">"Plain"</definedName>
        <definedName name="Cache">[1]Data!$A$1</definedName>
        <definedName name="Bound" comment="important">1</definedName>
        <definedName name="Z">42</definedName>
        <definedName name="Clone">{1,2}</definedName>
        <definedName name="clone" localSheetId="1">{1,2}</definedName>
        <definedName name="Clone" localSheetId="0">2</definedName>
        <definedName name="Empty"/>
        <definedName name="UnusedAlias">DeadEnd</definedName>
        <definedName name="DeadEnd">IFERROR(#REF!,1)</definedName>
        <definedName name="CycleA">CycleB</definedName>
        <definedName name="CycleB">CycleA</definedName>
        <definedName name="SelfRef">SelfRef</definedName>
        <definedName name="IndirectKey">INDIRECT("DeadEnd")</definedName>
        <definedName name="SUM">0</definedName>
        <definedName name="OR">0</definedName>
        <definedName name="Round">0</definedName>
        <definedName name="Outside">42</definedName>
        <definedName name="Field">42</definedName>"#;
    let body = r#"<f>SUM(OR(A1),ROUND(A2,0))&amp;"Z"&amp;[1]Data!Outside</f>
        <ext binding="Bound"/><f>Table1[Field]</f><t>孤立</t>"#;
    assert_unused(unused, "", body)
}

fn assert_unused(unused: &str, keep: &str, body: &str) -> Result<()> {
    let dir = tempfile::tempdir()?;
    let src = dir.path().join("graph.xlsx");
    let dest = dir.path().join("out.xlsx");
    let wb = fixture(&src, &format!("{unused}{keep}"), body, 0)?;
    let a = xlfix::diagnose(&src, &|_| {})?;
    let plan = a
        .report
        .plan_with(Scope::Optimize, |f| f.rule == "unused-names");
    assert_eq!(plan.actions.len(), 1);
    assert_eq!(
        plan.actions[0].count,
        unused.matches("<definedName ").count()
    );
    a.execute(&plan, &dest, &|_| {})?;
    let mut actual = String::new();
    ZipArchive::new(File::open(&dest)?)?
        .by_name("xl/workbook.xml")?
        .read_to_string(&mut actual)?;
    let expected = unused
        .lines()
        .fold(wb, |xml, line| xml.replace(line.trim(), ""));
    assert_eq!(actual, expected);
    assert!(xlfix::diagnose(&dest, &|_| {})?.report.optional.is_empty());
    Ok(())
}

#[test]
fn native_roots_and_chains_resolve_each_scope_and_reachable_cycles() -> Result<()> {
    let unused = r#"<definedName name="Rate">1</definedName>
        <definedName name="Rate" localSheetId="0">1</definedName>
        <definedName name="PivotKey">3</definedName>
        <definedName name="WrongSheet" localSheetId="0">4</definedName>"#;
    let keep = r#"<definedName name="Rate" localSheetId="1">IndirectRate+Leaf</definedName>
        <definedName name="Leaf">3</definedName>
        <definedName name="IndirectRate" localSheetId="0">1</definedName>
        <definedName name="IndirectRate" localSheetId="1">SheetA!IndirectRate</definedName>
        <definedName name="PivotKey" localSheetId="0">CycleA</definedName>
        <definedName name="CycleA">CycleB</definedName>
        <definedName name="CycleB">CycleA</definedName>
        <definedName name="_xlnm.Print_Titles">PrintKey</definedName>
        <definedName name="PrintKey">4</definedName>
        <definedName name="LinkKey">4</definedName>
        <definedName name="ListKey">4</definedName>
        <definedName name="ControlKey">4</definedName>
        <definedName name="Custom">_xlfn.LAMBDA(x,x+1)</definedName>"#;
    let body = r##"<f>rate+Custom(A1)</f><worksheetSource sheet="SheetA" name="PivotKey"/>
        <hyperlink location="#LinkKey"/><formula1>ListKey</formula1>
        <formControlPr fmlaLink="ControlKey"/>"##;
    assert_unused(unused, keep, body)
}

#[test]
fn formula_parameters_only_shadow_inside_their_lexical_scope() -> Result<()> {
    let unused = r#"<definedName name="Item">1</definedName>
        <definedName name="Argument">2</definedName>"#;
    let keep = r#"<definedName name="Initial">1</definedName>
        <definedName name="Item" localSheetId="0">4</definedName>
        <definedName name="Outside">3</definedName>"#;
    let body = r#"<f>LET(Item,SUM(1,2),Initial,Initial+Item,Item+SheetA!Item)</f>
        <f>_xlfn.LAMBDA(Argument,Argument+1)(A1)</f>
        <f>LET(Outside,1,Outside)+Outside</f>"#;
    assert_unused(unused, keep, body)
}

#[test]
fn query_table_follows_relationships_and_keeps_only_the_bound_local() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let src = dir.path().join("query.xlsx");
    let out = dir.path().join("result.xlsx");
    let unused = r#"<definedName name="Q">0</definedName><definedName name="Q" localSheetId="0">1</definedName>"#;
    let keep = r#"<definedName name="Q" localSheetId="1">SourceKey</definedName><definedName name="SourceKey">2</definedName>"#;
    let wb = fixture(&src, &format!("{unused}{keep}"), "", 0)?;
    let mut zip = ZipWriter::new_append(File::options().read(true).write(true).open(&src)?)?;
    for (part, xml) in [
        (
            "xl/worksheets/_rels/sheet1.xml.rels",
            r#"<Relationships><Relationship Id="t" Type="urn:/table" Target="../tables/table1.xml"/></Relationships>"#,
        ),
        (
            "xl/tables/_rels/table1.xml.rels",
            r#"<Relationships><Relationship Id="q" Type="urn:/queryTable" Target="/xl/queryTables/query1.xml"/></Relationships>"#,
        ),
        ("xl/queryTables/query1.xml", r#"<queryTable name="Q"/>"#),
    ] {
        zip.start_file(part, SimpleFileOptions::default())?;
        zip.write_all(xml.as_bytes())?;
    }
    zip.finish()?;
    let a = xlfix::diagnose(&src, &|_| {})?;
    let plan = a.report.plan_with(Scope::Optimize, |_| true);
    assert_eq!(plan.actions[0].count, 2);
    a.execute(&plan, &out, &|_| {})?;
    let mut actual = String::new();
    ZipArchive::new(File::open(&out)?)?
        .by_name("xl/workbook.xml")?
        .read_to_string(&mut actual)?;
    assert_eq!(actual, wb.replace(unused, ""));
    Ok(())
}

#[test]
fn renaming_user_definitions_does_not_change_cleanup() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let src = dir.path().join("rename.xlsx");
    let mut policy = Policy::from(Scope::Optimize);
    policy.dead_names = DeadNames::All;
    for name in [
        "普通名称",
        "IQ_Test",
        "Other_IQ_Test",
        "Test_IQ_",
        "EpmWorkbookOptions_1",
        "solver_adj",
        "SAPsysid",
        "EV__Value",
        "ExternalData_6",
        "_XLPrivate",
        "_XlFn.Custom",
        "_xlnm.Print_Area_Copy",
        "_X0User",
        "_Private",
        r"\User",
    ] {
        for (attrs, value, expected) in [
            ("", "#REF!", Some("dead-names")),
            ("", "SUM(#REF!,B2)", Some("dead-names")),
            ("", "42", Some("unused-names")),
            ("", "SUM(B2,2)", Some("unused-names")),
            ("hidden='1'", "SheetA!$A$1:$B$3", Some("unused-names")),
            ("", "\"payload\"", Some("unused-names")),
            ("hidden='1'", "\"c123\"", Some("unused-names")),
            ("hidden='1'", "42", Some("unused-names")),
            ("comment='note'", "42", Some("unused-names")),
        ] {
            let xml = format!("<definedName name='{name}' {attrs}>{value}</definedName>");
            for bound in [false, true] {
                let body = if bound {
                    format!("<queryTable name='{name}'/>")
                } else {
                    String::new()
                };
                fixture(&src, &xml, &body, 0)?;
                let report = xlfix::diagnose(&src, &|_| {})?.report;
                let plan = report.plan_with(policy.clone(), |_| true);
                let actual: Vec<_> = plan.actions.iter().map(|a| a.rule.as_str()).collect();
                let rule = expected.filter(|_| !bound);
                assert_eq!(actual, rule.as_slice(), "{xml} {body}");
            }
        }
    }
    Ok(())
}

#[test]
fn unused_names_cli_replay_and_uncertainty_guards() -> Result<()> {
    use std::process::Command;
    let dir = tempfile::tempdir()?;
    let src = dir.path().join("input.xlsx");
    let cli = || Command::new(env!("CARGO_BIN_EXE_xlfix"));
    let name = r#"<definedName name="Unused">SheetA!$A$1</definedName>"#;
    for body in ["<f>Broken", "<f>Broken</f><formula>"] {
        fixture(&src, name, body, 0)?;
        let a = xlfix::diagnose(&src, &|_| {})?;
        assert!(a.report.optional.is_empty());
        assert_eq!(a.report.metrics["unused_names_blocked"], 1);
    }
    // Leave enough compressible content for the name edits to survive the size guard.
    let rows: String = (1..=12)
        .map(|i| format!(r#"<row r="{i}"><c r="A{i}"><v>1</v></c></row>"#))
        .collect();
    fixture(
        &src,
        &(broken("Missing") + name),
        &format!("<sheetData>{rows}</sheetData>"),
        0,
    )?;
    for flags in [
        &["repair", "--include", "unused-names"][..],
        &["optimize", "--goals", "size", "--include", "unused-names"],
        &["optimize", "--include", "small-dead-names"],
        &["optimize", "--include", "single-char-names"],
        &["optimize", "--dead-names", "bad"],
    ] {
        assert!(
            !cli()
                .arg("plan")
                .arg(&src)
                .args(flags)
                .output()?
                .status
                .success()
        );
    }
    let make_plan = |flags: &[&str]| -> Result<_> {
        let result = cli()
            .arg("plan")
            .arg(&src)
            .arg("optimize")
            .args(flags)
            .output()?;
        assert!(result.status.success());
        Ok(result)
    };
    let regular = make_plan(&["--include", "dead-names"])?;
    let defaults = make_plan(&[])?;
    assert!(!String::from_utf8_lossy(&defaults.stderr).contains("\"inspect\""));
    assert!(
        serde_json::from_slice::<xlfix::Plan>(&defaults.stdout)?
            .actions
            .is_empty()
    );
    assert_eq!(
        make_plan(&["--dead-names", "default"])?.stdout,
        regular.stdout
    );
    let plan = make_plan(&["--include", "dead-names,unused-names"])?;
    let mut p: xlfix::Plan = serde_json::from_slice(&plan.stdout)?;
    assert_eq!(p.actions.len(), 2);
    let only_dead: xlfix::Plan = serde_json::from_slice(&regular.stdout)?;
    assert_eq!(only_dead.actions, p.actions[..1]);
    assert_eq!(only_dead.actions[0].rule, "dead-names");
    assert_eq!(only_dead.actions[0].count, 1);
    let path = dir.path().join("plan.json");
    let out = dir.path().join("result.xlsx");
    let apply = || cli().arg("apply").arg(&src).arg(&path).arg(&out).output();
    p.actions[1].count += 1;
    std::fs::write(&path, serde_json::to_vec(&p)?)?;
    assert!(!apply()?.status.success());
    assert!(!out.exists());
    std::fs::write(&path, &plan.stdout)?;
    let done = apply()?;
    assert!(done.status.success());
    assert_eq!(done.stdout, plan.stdout);
    assert_eq!(
        xlfix::diagnose(&out, &|_| {})?.report.metrics["defined_names"],
        0
    );
    let mut z = ZipWriter::new_append(File::options().read(true).write(true).open(&src)?)?;
    z.start_file("xl/vbaProject.bin", SimpleFileOptions::default())?;
    z.finish()?;
    let a = xlfix::diagnose(&src, &|_| {})?;
    assert_eq!(a.report.optional.len(), 2);
    assert!(a.report.optional.iter().all(|f| f.count == 1));
    assert_eq!(a.report.metrics["unused_names_blocked"], 0);
    Ok(())
}
