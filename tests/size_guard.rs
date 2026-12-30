use anyhow::Result;
use std::{
    cell::Cell,
    fs::{self, File},
    io::{Read, Write},
    path::Path,
    process::Command,
};
use xlfix::{DeadNames, Policy, Scope, diagnose_for, prepare_for};
use zip::{ZipArchive, ZipWriter, write::SimpleFileOptions};

const WB: &str = "xl/workbook.xml";
const SHEET: &str = "xl/worksheets/sheet1.xml";
const NS: &str = "http://schemas.openxmlformats.org/spreadsheetml/2006/main";

// Give the input a compression advantage over even level 9. Deleting one
// redundant cell must not make the workbook grow. With a second, profitable
// sheet, the size guard must consider the complete archive.
fn fixture(src: &Path, second: bool, repair: bool) -> Result<()> {
    let mut zip = ZipWriter::new(File::create(src)?);
    let mut part = |name: &str, body: &str, level: i64| -> Result<()> {
        zip.start_file(
            name,
            if level == 0 {
                SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored)
            } else {
                SimpleFileOptions::default().compression_level(Some(level))
            },
        )?;
        zip.write_all(body.as_bytes())?;
        Ok(())
    };
    let mut wb = format!(
        r#"<workbook xmlns="{NS}" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><sheets><sheet name="First" sheetId="1" r:id="r1"/>"#
    );
    let mut rels = String::from(
        r#"<Relationships><Relationship Id="r1" Type="urn:/worksheet" Target="worksheets/sheet1.xml"/>"#,
    );
    if second {
        wb.push_str(r#"<sheet name="Second" sheetId="2" r:id="r2"/>"#);
        rels.push_str(
            r#"<Relationship Id="r2" Type="urn:/worksheet" Target="worksheets/sheet2.xml"/>"#,
        );
    }
    wb.push_str("</sheets><definedNames>");
    if repair {
        wb.push_str(r#"<definedName name="Broken">#REF!A1</definedName><definedName name="Unused">#REF!</definedName>"#);
        for i in 0..512 {
            wb += &format!(r#"<definedName name="Keep_{i}">1</definedName>"#);
        }
    }
    wb.push_str("</definedNames></workbook>");
    part(WB, &wb, 10)?;
    part(
        "xl/_rels/workbook.xml.rels",
        &(rels + "</Relationships>"),
        10,
    )?;
    part(
        "xl/styles.xml",
        &format!(
            r#"<styleSheet xmlns="{NS}"><cellXfs count="2"><xf/><xf/></cellXfs></styleSheet>"#
        ),
        10,
    )?;
    for i in 1..=if second { 2 } else { 1 } {
        let mut xml = format!(r#"<worksheet xmlns="{NS}"><dimension ref="A1:C514"/><sheetData>"#);
        for r in 1..=512 {
            xml += &format!(r#"<row r="{r}"><c r="A{r}"><v>{r}</v></c></row>"#);
        }
        xml.push_str(r#"<row r="513"><c r="B513" s="0"/></row><row r="514"><c r="C514" s="1"/></row></sheetData></worksheet>"#);
        part(
            &format!("xl/worksheets/sheet{i}.xml"),
            &xml,
            if i == 1 { 10 } else { 0 },
        )?;
    }
    zip.finish()?;
    Ok(())
}

fn read(src: &Path, part: &str) -> Result<String> {
    let mut text = String::new();
    ZipArchive::new(File::open(src)?)?
        .by_name(part)?
        .read_to_string(&mut text)?;
    Ok(text)
}

#[test]
fn growth_restores_input_and_reports_actual_actions() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let src = dir.path().join("input.xlsx");
    fixture(&src, false, false)?;
    let a = prepare_for(&src, Scope::Optimize, &|_| {})?;
    let plan = a.report.plan(Scope::Optimize);
    assert_eq!(plan.actions.len(), 1);
    let dest = dir.path().join("result.xlsx");
    let fallback = Cell::new(false);
    let report = a.execute_with_report(&plan, &dest, &|e| match e.stage {
        "size-fallback" => assert!(!fallback.replace(true)),
        "sync" => assert!(fallback.get()),
        "repair-growth" => panic!("pure optimization reported as repair"),
        _ => {}
    })?;
    assert!(fallback.get());
    assert!(report.size_fallback, "{report:?}");
    assert_eq!(report.input_bytes, report.output_bytes);
    assert!(report.applied.actions.is_empty());
    assert_eq!(fs::read(&dest)?, fs::read(&src)?);
    assert_eq!(plan.actions.len(), 1);
    let copied = dir.path().join("copied.xlsx");
    let result = Command::new(env!("CARGO_BIN_EXE_xlfix"))
        .arg("optimize")
        .arg(&src)
        .arg(&copied)
        .output()?;
    assert!(result.status.success());
    assert!(String::from_utf8(result.stderr)?.contains("size-fallback"));
    assert_eq!(
        serde_json::from_slice::<xlfix::Plan>(&result.stdout)?,
        report.applied
    );
    assert_eq!(fs::read(&copied)?, fs::read(&src)?);
    // Empty plans go straight to a byte-for-byte copy, without sealing a candidate.
    let a = diagnose_for(&src, Scope::Repair, &|_| {})?;
    let p = a.report.plan(Scope::Repair);
    assert!(p.actions.is_empty());
    let out = dir.path().join("empty.xlsx");
    let r = a.execute_with_report(&p, &out, &|e| {
        assert!(!matches!(e.stage, "write" | "seal" | "size-fallback"));
    })?;
    assert!(!r.size_fallback);
    assert_eq!(fs::read(out)?, fs::read(src)?);
    Ok(())
}

#[test]
fn whole_file_savings_allow_both_sheets_and_match_uncached_output() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let src = dir.path().join("two.xlsx");
    fixture(&src, true, false)?;
    let mut expected = None;
    for cached in [false, true] {
        let analyze = if cached { prepare_for } else { diagnose_for };
        let a = analyze(&src, Scope::Optimize, &|_| {})?;
        let p = a.report.plan(Scope::Optimize);
        assert_eq!(p.actions.len(), 2);
        let dest = dir.path().join(format!("{cached}.xlsx"));
        let r = a.execute_with_report(&p, &dest, &|_| {})?;
        assert!(!r.size_fallback, "{r:?}");
        assert_eq!(r.applied, p);
        assert!(!read(&dest, SHEET)?.contains("B513"));
        assert!(!read(&dest, "xl/worksheets/sheet2.xml")?.contains("B513"));
        assert!(r.output_bytes < r.input_bytes);
        let output = fs::read(&dest)?;
        assert_eq!(expected.get_or_insert_with(|| output.clone()), &output);
    }
    let result = Command::new(env!("CARGO_BIN_EXE_xlfix"))
        .arg("optimize")
        .arg(&src)
        .arg(dir.path().join("cli.xlsx"))
        .output()?;
    assert!(result.status.success());
    let effective: xlfix::Plan = serde_json::from_slice(&result.stdout)?;
    assert_eq!(effective.actions.len(), 2);
    assert_eq!(fs::read(dir.path().join("cli.xlsx"))?, expected.unwrap());
    Ok(())
}

#[test]
fn a_selected_repair_survives_growth_even_with_an_optimization_in_the_same_part() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let src = dir.path().join("input.xlsx");
    fixture(&src, false, true)?;
    let a = xlfix::diagnose(&src, &|_| {})?;
    let mut policy = Policy::from(Scope::Optimize);
    policy.dead_names = DeadNames::Small;
    let p = a.report.plan(policy);
    assert!(p.actions.iter().any(|a| a.scope == Scope::Repair));
    assert!(p.actions.iter().any(|a| a.rule == "dead-names"));
    assert!(p.actions.iter().any(|a| a.rule == "blank-styles"));
    let dest = dir.path().join("result.xlsx");
    let growth = Cell::new(false);
    let r = a.execute_with_report(&p, &dest, &|e| match e.stage {
        "repair-growth" => assert!(!growth.replace(true)),
        "sync" => assert!(growth.get()),
        "size-fallback" => panic!("repair rolled back"),
        _ => {}
    })?;
    assert!(growth.get());
    assert!(!r.size_fallback);
    assert_eq!(r.applied, p);
    assert!(r.output_bytes > r.input_bytes, "{r:?}");
    assert!(!read(&dest, SHEET)?.contains("B513"));
    let wb = read(&dest, WB)?;
    assert!(wb.contains(r#"name="Broken">#REF!</definedName>"#));
    assert!(!wb.contains(r#"name="Unused""#));
    Ok(())
}
