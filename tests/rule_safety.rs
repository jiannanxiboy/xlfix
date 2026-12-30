use anyhow::Result;
use std::{
    fs::File,
    io::{Read, Write},
    path::Path,
};
use xlfix::{Scope, diagnose};
use zip::{ZipArchive, ZipWriter, write::SimpleFileOptions};

const WB: &str = "xl/workbook.xml";
const RELS: &str = "xl/_rels/workbook.xml.rels";
const SHEET: &str = "xl/worksheets/sheet1.xml";
const LINK: &str = "xl/externalLinks/externalLink1.xml";
const LONG: &str = "ThisSheetNameIsDeliberatelyLongerThanThirtyOneCharacters";
const R: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";

fn package(path: &Path, parts: &[(&str, &str)]) -> Result<()> {
    let mut z = ZipWriter::new(File::create(path)?);
    for &(name, xml) in parts {
        z.start_file(
            name,
            SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored),
        )?;
        z.write_all(xml.as_bytes())?;
    }
    z.finish()?;
    Ok(())
}

fn read(path: &Path, part: &str) -> Result<String> {
    let mut xml = String::new();
    ZipArchive::new(File::open(path)?)?
        .by_name(part)?
        .read_to_string(&mut xml)?;
    Ok(xml)
}

fn external(path: &Path, formula: &str, other: &str, last: &str) -> Result<()> {
    let names: String = (0..10000)
        .map(|i| format!(r#"<definedName name="Keep_{i}">1</definedName>"#))
        .collect();
    let titles: String = (2..499)
        .map(|i| format!(r#"<sheetName val="Spare{i}"/>"#))
        .collect();
    let rows: String = (0..499)
        .map(|i| format!(r#"<sheetData sheetId="{i}"/>"#))
        .collect();
    package(
        path,
        &[
            (
                WB,
                &format!(
                    r#"<workbook xmlns:r="{R}"><externalReferences><externalReference r:id="e"/></externalReferences><definedNames><definedName name="Bad">#REF!A1</definedName>{names}</definedNames></workbook>"#
                ),
            ),
            (
                RELS,
                r#"<Relationships><Relationship Id="e" Type="/externalLink" Target="externalLinks/externalLink1.xml"/></Relationships>"#,
            ),
            (
                SHEET,
                &format!("<worksheet><f>[1]Source!A1</f><f>{formula}</f></worksheet>"),
            ),
            (
                LINK,
                &format!(
                    r#"<externalLink><externalBook><sheetNames><sheetName val="Source"/><sheetName val="{other}"/>{titles}<sheetName val="{last}"/></sheetNames><sheetDataSet>{rows}<sheetData sheetId="499"><row><cell><v>{LONG}</v></cell></row></sheetData></sheetDataSet></externalBook></externalLink>"#
                ),
            ),
        ],
    )
}

#[test]
fn encoded_references_keep_their_cache_and_index() -> Result<()> {
    let dir = tempfile::tempdir()?;
    for (i, (reference, title)) in [
        ("&#91;1]Other!A1", "Other"),
        ("&#x5B;&#49;&#93;O&#116;her!A1", "Other"),
        ("'[1]A&amp;B'!A1", "A&#38;B"),
    ]
    .into_iter()
    .enumerate()
    {
        let src = dir.path().join("in.xlsx");
        let out = dir.path().join(format!("out{i}.xlsx"));
        external(&src, reference, title, "Last")?;
        let a = diagnose(&src, &|_| {})?;
        let p = a.report.plan(Scope::Optimize);
        assert_eq!(
            p.actions
                .iter()
                .find(|f| f.rule == "compact-links")
                .map(|f| f.count),
            Some(497)
        );
        a.execute(&p, &out, &|_| {})?;
        let xml = read(&out, LINK)?;
        assert!(xml.contains(&format!(r#"<sheetName val="{title}"/>"#)));
        assert!(xml.contains(r#"<sheetData sheetId="1"/><sheetData sheetId="2">"#));
        assert_eq!(read(&src, SHEET)?, read(&out, SHEET)?);
    }
    Ok(())
}

#[test]
fn incomplete_reference_evidence_disables_compaction() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let src = dir.path().join("in.xlsx");
    for reference in [
        "[<![CDATA[1]]>]Other!A1",
        "'[1]Source!Other'!A1",
        "&#91;1]A:B!A1",
    ] {
        external(&src, reference, "Other", "Last")?;
        let a = diagnose(&src, &|_| {})?;
        assert!(
            !a.report.findings.iter().any(|f| f.rule == "compact-links"),
            "{reference}"
        );
    }
    Ok(())
}

#[test]
fn aliases_for_the_same_external_part_cannot_be_pruned_independently() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let src = dir.path().join("in.xlsx");
    external(&src, "[2]Other!A1", "Other", "Last")?;
    let wb = read(&src, WB)?.replace(
        "</externalReferences>",
        r#"<externalReference r:id="alias"/></externalReferences>"#,
    );
    let rels = read(&src, RELS)?.replace(
        "</Relationships>",
        r#"<Relationship Id="alias" Type="/externalLink" Target="/xl/./externalLinks/externalLink1.xml"/></Relationships>"#,
    );
    let sheet = read(&src, SHEET)?;
    let link = read(&src, LINK)?;
    package(
        &src,
        &[(WB, &wb), (RELS, &rels), (SHEET, &sheet), (LINK, &link)],
    )?;
    let a = diagnose(&src, &|_| {})?;
    assert!(!a.report.findings.iter().any(|f| f.rule == "compact-links"));
    Ok(())
}

#[test]
fn an_empty_title_repair_target_is_not_removed_by_compaction() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let src = dir.path().join("in.xlsx");
    let out = dir.path().join("out.xlsx");
    external(&src, "1", LONG, "Last")?;
    let a = diagnose(&src, &|_| {})?;
    let p = a.report.plan(Scope::Optimize);
    assert!(
        p.actions
            .iter()
            .any(|f| f.rule == "compact-links" && f.count == 497)
    );
    a.execute(&p, &out, &|_| {})?;
    let xml = read(&out, LINK)?;
    assert!(xml.contains(&format!(r#"<sheetName val="{}"/>"#, &LONG[..31])));
    assert!(xml.contains(r#"<sheetData sheetId="1"/><sheetData sheetId="2">"#));
    Ok(())
}

#[test]
fn title_and_compaction_are_independently_selectable() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let src = dir.path().join("in.xlsx");
    external(&src, "[1]Other!A1", "Other", LONG)?;
    for (shorten, compact) in [(true, false), (true, true), (false, true)] {
        let out = dir.path().join(format!("{shorten}-{compact}.xlsx"));
        let a = diagnose(&src, &|_| {})?;
        let mut p = a.report.plan(Scope::Optimize);
        p.actions.retain(|f| match f.rule.as_str() {
            "link-title" => shorten,
            "compact-links" => compact,
            _ => false,
        });
        assert_eq!(p.actions.len(), usize::from(shorten) + usize::from(compact));
        assert_eq!(a.execute_with_report(&p, &out, &|_| {})?.applied, p);
        let xml = read(&out, LINK)?;
        let title = if shorten { &LONG[..31] } else { LONG };
        assert!(xml.contains(&format!(r#"<sheetName val="{title}"/>"#)));
        assert!(xml.contains(&format!("<v>{LONG}</v>")));
        assert_eq!(
            xml.matches("<sheetName ").count(),
            if compact { 3 } else { 500 }
        );
    }
    Ok(())
}

#[test]
fn title_repair_refuses_collisions_and_lookalikes() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let src = dir.path().join("in.xlsx");
    for body in [
        format!(
            r#"<sheetName val="{LONG}"/><sheetName val="{}"/>"#,
            LONG[..31].to_lowercase()
        ),
        format!(r#"<!--<sheetName val="{LONG}"/>-->"#),
    ] {
        package(
            &src,
            &[
                (
                    WB,
                    "<workbook><definedNames><definedName name='Bad'>#REF!A1</definedName></definedNames></workbook>",
                ),
                (
                    LINK,
                    &format!(
                        "<externalLink><externalBook><sheetNames>{body}</sheetNames></externalBook></externalLink>"
                    ),
                ),
            ],
        )?;
        assert!(
            !diagnose(&src, &|_| {})?
                .report
                .findings
                .iter()
                .any(|f| f.rule == "link-title")
        );
    }
    Ok(())
}

#[test]
fn only_the_relationship_owning_the_placeholder_can_be_removed() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let src = dir.path().join("in.xlsx");
    for (id, target, ocx_id, expected) in [
        ("rId3", "../activeX/activeX2.xml", "o", false),
        ("rId3", "../activeX/activeX1.xml", "other", false),
        ("rId8", "../activeX/activeX1.xml", "o", true),
    ] {
        package(
            &src,
            &[
                (WB, "<workbook/>"),
                (
                    SHEET,
                    &format!(
                        r#"<worksheet xmlns:r="{R}"><controls><control r:id="{id}"/></controls></worksheet>"#
                    ),
                ),
                (
                    "xl/worksheets/_rels/sheet1.xml.rels",
                    &format!(
                        r#"<Relationships><Relationship Id="{id}" Type="{R}/control" Target="{target}"/></Relationships>"#
                    ),
                ),
                ("xl/activeX/activeX1.bin", "binary"),
                (
                    "xl/activeX/activeX1.xml",
                    &format!(r#"<ocx xmlns:r="{R}" r:id="{ocx_id}"/>"#),
                ),
                (
                    "xl/activeX/_rels/activeX1.xml.rels",
                    &format!(
                        r#"<Relationships><Relationship Id="o" Type="{R}/oleObject" TargetMode="External" Target="C:\temp\mock.ocx"/></Relationships>"#
                    ),
                ),
            ],
        )?;
        let a = diagnose(&src, &|_| {})?;
        let p = a.report.plan(Scope::Repair);
        assert_eq!(
            p.actions.iter().any(|f| f.rule == "control"),
            expected,
            "{target}, {ocx_id}"
        );
        if expected {
            let out = dir.path().join("out.xlsx");
            a.execute(&p, &out, &|_| {})?;
            assert!(!read(&out, SHEET)?.contains("<controls>"));
        }
    }
    Ok(())
}

#[test]
fn unresolved_sheet_ownership_keeps_possible_locals_and_dependencies() -> Result<()> {
    let dir = tempfile::tempdir()?;
    for (i, target) in [
        "./worksheets/sheet1.xml",
        "/xl/worksheets/../worksheets/sheet1.xml",
        "worksheets/missing.xml",
    ]
    .into_iter()
    .enumerate()
    {
        let src = dir.path().join("in.xlsx");
        let out = dir.path().join(format!("out{i}.xlsx"));
        package(
            &src,
            &[
                (
                    WB,
                    &format!(
                        r#"<workbook xmlns:r="{R}"><sheets><sheet name="S" r:id="s"/></sheets><definedNames><definedName name="Rate" localSheetId="0">Amount</definedName><definedName name="Amount">42</definedName><definedName name="Rate">1</definedName><definedName name="Spare">0</definedName></definedNames></workbook>"#
                    ),
                ),
                (
                    RELS,
                    &format!(
                        r#"<Relationships><Relationship Id="s" Type="/worksheet" Target="{target}"/></Relationships>"#
                    ),
                ),
                // Leave room for Excel's ZIP headers so the size guard cannot mask an edit.
                (
                    SHEET,
                    &format!("<worksheet><f>Rate+A1</f>{}</worksheet>", " ".repeat(2048)),
                ),
            ],
        )?;
        let a = diagnose(&src, &|_| {})?;
        let p = a
            .report
            .plan_with(Scope::Optimize, |f| f.rule == "unused-names");
        assert!(!a.execute_with_report(&p, &out, &|_| {})?.size_fallback);
        let wb = read(&out, WB)?;
        assert!(wb.contains(r#"name="Rate" localSheetId="0""#), "{target}");
        assert!(wb.contains(r#"name="Amount""#));
        assert_eq!(wb.contains(r#"name="Rate">1"#), i == 2);
        assert!(!wb.contains("Spare"));
    }
    Ok(())
}

#[test]
fn name_only_repair_does_not_hide_other_opening_defects() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let src = dir.path().join("in.xlsx");
    let partial = dir.path().join("partial.xlsx");
    let out = dir.path().join("out.xlsx");
    let names = "<definedName name='first'>#REF!B2</definedName><definedName name='last'>#REF!$XFD$1048576</definedName><definedName name='encoded'>&#35;REF!$b4</definedName>";
    let keep = r##"<definedName name='string'>"#REF!A1"</definedName><definedName name='formula'>1+#REF!A1</definedName><definedName name='range'>#REF!A1:A2</definedName><definedName name='col'>#REF!XFE1</definedName><definedName name='row'>#REF!A0</definedName><!--<definedName name='comment'>#REF!A1</definedName>-->"##;
    let wb = format!("\u{feff}<workbook><definedNames>{names}{keep}</definedNames></workbook>");
    let sheet = "<worksheet><sheetData><row><c><f t='normal'>=1=1</f><v>1</v></c></row></sheetData><pageSetup orientation='portrait' copies='0'/></worksheet>";
    let link = format!(
        r#"<externalBook><sheetNames><sheetName val="{LONG}"/></sheetNames></externalBook>"#
    );
    package(&src, &[(WB, &wb), (SHEET, sheet), (LINK, &link)])?;
    let a = diagnose(&src, &|_| {})?;
    let mut p = a.report.plan(Scope::Repair);
    p.actions.retain(|f| f.rule == "name-ref");
    assert_eq!(p.actions[0].count, 3);
    a.execute(&p, &partial, &|_| {})?;
    let fixed = read(&partial, WB)?;
    assert!(fixed.contains(keep));
    assert_eq!(fixed.matches(">#REF!</definedName>").count(), 3);
    assert_eq!(read(&partial, SHEET)?, sheet);
    let a = diagnose(&partial, &|_| {})?;
    let p = a.report.plan(Scope::Repair);
    assert_eq!(
        p.actions
            .iter()
            .map(|f| f.rule.as_str())
            .collect::<Vec<_>>(),
        ["link-title", "formula", "copies"]
    );
    a.execute(&p, &out, &|_| {})?;
    assert_eq!(
        read(&out, SHEET)?,
        sheet
            .replace("=1=1", "1=1")
            .replace("copies='0'", "copies='1'")
    );
    assert_eq!(read(&out, LINK)?, link.replace(LONG, &LONG[..31]));
    assert!(diagnose(&out, &|_| {})?.report.findings.is_empty());
    Ok(())
}

#[test]
fn xml_offsets_keep_caches_followers_extensions_and_unselected_attributes() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let src = dir.path().join("in.xlsx");
    let name = "xl/worksheets/data.xml";
    let head = "\u{feff}<x:worksheet xmlns:x='http://schemas.openxmlformats.org/spreadsheetml/2006/main' xmlns:y='urn:other'><x:sheetData><x:row><x:c>";
    let body = r#"<x:f t='shared' si='1'> =A2=B3</x:f><x:v>1</x:v></x:c><x:c><x:f t='shared' si='1'/></x:c><x:c><x:f t='array'>&#61;SUM(A1:A2)</x:f></x:c><x:c><x:f><![CDATA[=2+3]]></x:f></x:c><x:c><x:f>A1=B1</x:f></x:c><x:c><y:f>=9</y:f></x:c></x:row></x:sheetData><!--<f>=1</f><pageSetup copies="0"/>--><x:pageSetup orientation="landscape" copies = '00' foo="0"></x:pageSetup><x:extLst><x:pageSetup copies="0"/><x:f>=9</x:f></x:extLst></x:worksheet>"#;
    let sheet = format!("{head}{}{body}", " ".repeat((1 << 20) - head.len() - 4));
    package(&src, &[(WB, "<workbook/>"), (name, &sheet)])?;
    for rule in ["formula", "copies"] {
        let out = dir.path().join(format!("{rule}.xlsx"));
        let a = diagnose(&src, &|_| {})?;
        let mut p = a.report.plan(Scope::Repair);
        assert_eq!(p.actions.len(), 2);
        p.actions.retain(|f| f.rule == rule);
        assert_eq!(p.actions[0].count, if rule == "formula" { 3 } else { 1 });
        a.execute(&p, &out, &|_| {})?;
        let expected = if rule == "formula" {
            sheet
                .replace(" =A2", " A2")
                .replace("&#61;SUM", "SUM")
                .replace("[=2+3", "[2+3")
        } else {
            sheet.replace("'00'", "'1'")
        };
        assert!(read(&out, name)? == expected);
    }
    Ok(())
}

#[test]
fn normal_indices_come_from_actual_collections() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let src = dir.path().join("in.xlsx");
    let out = dir.path().join("out.xlsx");
    let path = "xl/styles.xml";
    let xml = "\u{feff}<?xml version='1.0'?>\n<styleSheet><fonts><font/></fonts><fills><fill/></fills><borders><border/></borders><cellStyleXfs count='2'><xf/><xf/></cellStyleXfs><cellXfs><xf xfId='1'/></cellXfs><cellStyles count='1'>\n<cellStyle xfId='0' builtinId='1' name='Other'/></cellStyles></styleSheet>";
    for bad in [
        xml.replace("builtinId='1'", "builtinId='0'"),
        xml.replace("Other", "nOrMaL"),
        xml.replace("count='2'", "count='3'"),
        xml.replace("xfId='1'", "xfId='2'"),
        xml.replace("<font/>", ""),
    ] {
        package(&src, &[(WB, "<workbook/>"), (path, &bad)])?;
        assert!(diagnose(&src, &|_| {})?.report.findings.is_empty());
    }
    package(&src, &[(WB, "<workbook/>"), (path, xml)])?;
    let a = diagnose(&src, &|_| {})?;
    let p = a.report.plan(Scope::Repair);
    assert_eq!(p.actions[0].rule, "normal");
    a.execute(&p, &out, &|_| {})?;
    let text = read(&out, path)?;
    assert!(text.contains("<cellStyleXfs count='3'><xf/><xf/>"));
    assert!(text.contains("<cellStyles count='2'>"));
    assert!(text.contains(r#"<cellStyle name="Normal" xfId="2" builtinId="0"/>"#));
    assert!(text.contains("<cellXfs><xf xfId='1'/></cellXfs>"));
    assert!(diagnose(&out, &|_| {})?.report.findings.is_empty());
    Ok(())
}

#[test]
fn query_fields_resolve_by_column_id_and_require_consistent_edges() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let src = dir.path().join("in.xlsx");
    let query = "<queryTable name='ImportData'><queryTableRefresh unboundColumnsLeft='1' unboundColumnsRight='1'><queryTableFields count='4'><queryTableField tableColumnId='4' dataBound='false'/><queryTableField tableColumnId='2' dataBound='true'/><queryTableField tableColumnId='1' dataBound='0'/><queryTableField tableColumnId='3'/></queryTableFields></queryTableRefresh></queryTable>";
    let write = |group: &str, q: &str| {
        package(
            &src,
            &[
                (
                    WB,
                    &format!(
                        "<workbook xmlns:r='{R}'><sheets><sheet name=\"Sam's &amp; Co\" r:id='s'/></sheets>{group}<calcPr/></workbook>"
                    ),
                ),
                (
                    RELS,
                    "<Relationships><Relationship Id='s' Type='/worksheet' Target='./worksheets/sheet1.xml'/></Relationships>",
                ),
                (SHEET, "<worksheet/>"),
                (
                    "xl/worksheets/_rels/sheet1.xml.rels",
                    "<Relationships><Relationship Id='t' Type='/table' Target='/xl/tables/t.xml'/></Relationships>",
                ),
                (
                    "xl/tables/t.xml",
                    "<table tableType='queryTable' ref='Z7:AC20'><tableColumns count='4'><tableColumn id='1'/><tableColumn id='2'/><tableColumn id='3'/><tableColumn id='4'/></tableColumns></table>",
                ),
                (
                    "xl/tables/_rels/t.xml.rels",
                    "<Relationships><Relationship Id='q' Type='/queryTable' Target='../queryTables/./q.xml'/></Relationships>",
                ),
                ("xl/queryTables/q.xml", q),
            ],
        )
    };
    for (i, group) in ["", "<definedNames/>", "<definedNames></definedNames>"]
        .iter()
        .enumerate()
    {
        write(group, query)?;
        let out = dir.path().join(format!("{i}.xlsx"));
        let a = diagnose(&src, &|_| {})?;
        let p = a.report.plan(Scope::Repair);
        assert_eq!(p.actions.len(), 1);
        assert_eq!(p.actions[0].rule, "query-range");
        a.execute(&p, &out, &|_| {})?;
        let text = read(&out, WB)?;
        assert!(text.contains(r#"<definedNames><definedName name="ImportData" localSheetId="0" hidden="1">'Sam''s &amp; Co'!$AA$7:$AB$20</definedName></definedNames><calcPr/>"#));
        assert!(diagnose(&out, &|_| {})?.report.findings.is_empty());
    }
    for q in [
        query.replace("true", "false"),
        query.replace("count='4'", "count='3'"),
        query.replace("tableColumnId='4'", "tableColumnId='2'"),
        query.replace("false", "no"),
    ] {
        write("", &q)?;
        assert!(diagnose(&src, &|_| {})?.report.findings.is_empty());
    }
    Ok(())
}

#[test]
fn large_link_in_a_small_workbook_preserves_xml_spacing_and_live_rows() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let src = dir.path().join("in.xlsx");
    let out = dir.path().join("out.xlsx");
    external(&src, "[1]Other!A1", "Other", "Last")?;
    let wb = format!(
        r#"<workbook xmlns:r="{R}"><externalReferences><externalReference r:id="e"/></externalReferences></workbook>"#
    );
    let link = read(&src, LINK)?
        .replace("<sheetNames>", "<sheetNames>\n  ")
        .replace("<sheetData sheetId=", "\r\n <sheetData sheetId=");
    let sheet = read(&src, SHEET)?;
    let rels = read(&src, RELS)?;
    package(
        &src,
        &[(WB, &wb), (LINK, &link), (SHEET, &sheet), (RELS, &rels)],
    )?;
    let a = diagnose(&src, &|_| {})?;
    let p = a.report.plan(Scope::Optimize);
    assert_eq!(p.actions.len(), 1);
    assert_eq!(
        (&*p.actions[0].rule, p.actions[0].count),
        ("compact-links", 497)
    );
    a.execute(&p, &out, &|_| {})?;
    let text = read(&out, LINK)?;
    assert!(text.contains("<sheetNames>\n  <sheetName val=\"Source\"/>"));
    assert!(text.contains("<sheetName val=\"Other\"/>"));
    assert!(text.contains("\r\n <sheetData sheetId=\"2\"><row>"));
    assert_eq!(text.matches("<sheetData ").count(), 3);
    Ok(())
}

#[test]
fn unknown_long_title_is_reported_without_guessing_the_original() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let src = dir.path().join("in.xlsx");
    let title = "明".repeat(32);
    let link = format!(
        r#"<externalBook><sheetNames><sheetName val="{title}"/></sheetNames></externalBook>"#
    );
    package(&src, &[(WB, "<workbook/>"), (LINK, &link)])?;
    let a = diagnose(&src, &|_| {})?;
    assert_eq!(a.report.metrics["long_external_titles"], 1);
    assert!(a.report.findings.is_empty());
    Ok(())
}

#[test]
fn same_sheet_recovery_repairs_take_priority_without_blocking_another_sheet() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let src = dir.path().join("in.xlsx");
    let out = dir.path().join("out.xlsx");
    let ns = "http://schemas.openxmlformats.org/spreadsheetml/2006/main";
    let wb = format!(
        r#"<workbook xmlns="{ns}" xmlns:r="{R}"><sheets><sheet name="First" r:id="s1"/><sheet name="Second" r:id="s2"/></sheets></workbook>"#
    );
    let rels = "<Relationships><Relationship Id='s1' Type='/worksheet' Target='worksheets/sheet1.xml'/><Relationship Id='s2' Type='/worksheet' Target='worksheets/sheet2.xml'/></Relationships>";
    let other = "xl/worksheets/sheet2.xml";
    let styles =
        format!(r#"<styleSheet xmlns="{ns}"><cellXfs count="2"><xf/><xf/></cellXfs></styleSheet>"#);
    let sheet = format!(
        r#"<worksheet xmlns="{ns}"><dimension ref="A1:C3"/><sheetData><row r="1"><c r="A1"><v>1</v></c></row><row r="2"><c r="B2" s="0"/></row><row r="3"><c r="C3" s="1"/></row></sheetData></worksheet>"#
    );
    let first = sheet.replace("</worksheet>", "<pageSetup copies='0'/></worksheet>");
    package(
        &src,
        &[
            (WB, &wb),
            (RELS, rels),
            ("xl/styles.xml", &styles),
            (SHEET, &first),
            (other, &sheet),
        ],
    )?;
    let a = xlfix::prepare_for(&src, Scope::Optimize, &|_| {})?;
    let p = a.report.plan(Scope::Optimize);
    assert_eq!(p.actions.len(), 2);
    assert!(
        p.actions
            .iter()
            .any(|f| f.rule == "copies" && f.object == SHEET)
    );
    assert!(
        p.actions
            .iter()
            .any(|f| f.rule == "blank-styles" && f.object == other)
    );
    a.execute(&p, &out, &|_| {})?;
    assert_eq!(
        read(&out, SHEET)?,
        first.replace("copies='0'", "copies='1'")
    );
    assert!(!read(&out, other)?.contains("B2\" s="));
    Ok(())
}
