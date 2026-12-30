//! Public protocol fixtures contain no private workbook content.
use anyhow::Result;
use serde_json::{Value, json};
use std::{
    cell::RefCell,
    fs::{self, File},
    io::Write,
    path::Path,
    process::Command,
};
use xlfix::{
    client::{self, Code, ExecuteRequest, Stage, Status},
    open_client,
};
use zip::{ZipWriter, write::SimpleFileOptions};

const SHEET: &str = "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml";
const BROKEN: &str = "<sheetData><row><c><f>=3+4</f></c></row></sheetData><pageSetup copies='0'/>";

fn package(path: &Path, mime: &str, body: &str, extra: Option<(&str, &[u8])>) -> Result<()> {
    let mut z = ZipWriter::new(File::create(path)?);
    let mut part = |path: &str, bytes: &[u8]| -> Result<()> {
        z.start_file(path, SimpleFileOptions::default())?;
        z.write_all(bytes)?;
        Ok(())
    };
    part("[Content_Types].xml",format!("<Types xmlns='http://schemas.openxmlformats.org/package/2006/content-types'><Override PartName='/xl/workbook.xml' ContentType='{mime}'/></Types>").as_bytes())?;
    part("_rels/.rels",b"<Relationships xmlns='http://schemas.openxmlformats.org/package/2006/relationships'><Relationship Id='r1' Type='http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument' Target='xl/workbook.xml'/></Relationships>")?;
    let wb = if let Some(("xl/workbook.xml", bytes)) = extra {
        bytes
    } else {
        b"<workbook xmlns='http://schemas.openxmlformats.org/spreadsheetml/2006/main'><sheets/><definedNames/></workbook>"
    };
    part("xl/workbook.xml", wb)?;
    part(
        "xl/worksheets/sheet1.xml",
        format!("<worksheet>{body}</worksheet>").as_bytes(),
    )?;
    if let Some((name, bytes)) = extra
        && name != "xl/workbook.xml"
    {
        part(name, bytes)?;
    }
    z.finish()?;
    Ok(())
}

fn submitted(p: &client::ClientPlan) -> ExecuteRequest {
    ExecuteRequest {
        protocol_version: "0.2".into(),
        plan: client::SubmittedPlan::Client(p.clone()),
        confirmed_action_ids: vec![],
    }
}

fn rejected(path: &Path, code: Code) {
    let e = open_client(path, &|_| {})
        .err()
        .expect("must reject before diagnosis");
    assert_eq!(e.code, code);
    assert_eq!(e.stage, Stage::Inspect);
}

#[test]
fn workbook_root_depth_and_closing_tag_are_checked() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("book.xlsx");
    let open = "<workbook xmlns='http://schemas.openxmlformats.org/spreadsheetml/2006/main'>";
    for (xml, code) in [
        (format!("{open}<sheet></workbook>"), Code::Corrupt),
        ("<other/>".into(), Code::UnsupportedFormat),
        (
            format!(
                "{open}{}{}</workbook>",
                "<x>".repeat(256),
                "</x>".repeat(256)
            ),
            Code::ZipLimit,
        ),
    ] {
        package(&path, SHEET, "", Some(("xl/workbook.xml", xml.as_bytes())))?;
        rejected(&path, code);
    }
    Ok(())
}

#[test]
fn format_and_archive_limits_are_checked_before_analysis() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("book.xlsx");
    for (mime, code) in [
        (
            "application/vnd.ms-excel.sheet.macroEnabled.main+xml",
            Code::MacroEnabled,
        ),
        (
            "application/vnd.ms-excel.sheet.binary.macroEnabled.main",
            Code::BinaryWorkbook,
        ),
        ("application/msword", Code::UnsupportedFormat),
    ] {
        package(&path, mime, "", None)?;
        rejected(&path, code);
    }
    for (name, code) in [
        ("_xmlsignatures/sig1.xml", Code::Signed),
        ("xl/vbaProject.bin", Code::MacroEnabled),
        ("xl/workbook.bin", Code::BinaryWorkbook),
        ("../other.xml", Code::Corrupt),
    ] {
        package(&path, SHEET, "", Some((name, b"test")))?;
        rejected(&path, code);
    }
    package(&path, SHEET, "", Some(("xl/large.bin", &vec![0; 2 << 20])))?;
    rejected(&path, Code::ZipLimit);
    package(&path, SHEET, "", None)?;
    let other = dir.path().join("book.xls");
    fs::copy(&path, &other)?;
    rejected(&other, Code::FormatMismatch);
    let bytes = fs::read(&path)?;
    let mut corrupt = bytes.clone();
    let eocd = bytes.len() - 22;
    corrupt[eocd + 10..eocd + 12].copy_from_slice(&5000u16.to_le_bytes());
    fs::write(&path, corrupt)?;
    rejected(&path, Code::ZipLimit);
    fs::write(&path, &bytes[..eocd])?;
    rejected(&path, Code::Corrupt);
    fs::write(&path, b"not a workbook")?;
    rejected(&path, Code::UnsupportedFormat);
    Ok(())
}

fn ole(path: &Path, name: &str, bytes: &[u8]) -> Result<()> {
    let mut file = cfb::create(path)?;
    file.create_stream(name)?.write_all(bytes)?;
    Ok(())
}

#[test]
fn biff_version_encryption_and_risk_cannot_be_changed_by_a_client() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let src = dir.path().join("test.xls");
    ole(&src, "EncryptedPackage", b"x")?;
    rejected(&src, Code::Encrypted);
    ole(&src, "Workbook", &[9, 8, 4, 0, 0, 5, 5, 0, 10, 0, 0, 0])?;
    rejected(&src, Code::UnsupportedBiff);
    ole(
        &src,
        "Workbook",
        &[9, 8, 4, 0, 0, 6, 5, 0, 47, 0, 0, 0, 10, 0, 0, 0],
    )?;
    rejected(&src, Code::Encrypted);
    let mut bytes = vec![9, 8, 16, 0, 0, 6, 5, 0];
    bytes.extend([0; 12]);
    bytes.extend([224, 0, 16, 0]);
    bytes.extend([0; 16]);
    // One BOUNDSHEET, then EOF and a complete worksheet substream.
    bytes.extend([133, 0, 9, 0, 57, 0, 0, 0, 0, 0, 1, 0, b'A', 10, 0, 0, 0]);
    bytes.extend([9, 8, 16, 0, 0, 6, 16, 0]);
    bytes.extend([0; 12]);
    bytes.extend([3, 2, 14, 0]); // NUMBER at A1
    bytes.extend([0; 14]);
    bytes.extend([10, 0, 0, 0]);
    ole(&src, "Workbook", &bytes)?;
    let out = dir.path().join("result.xls");
    let mut job = open_client(&src, &|_| {})?;
    let p = job.inspect()?.repair;
    assert_eq!(p.actions[0].rule, "rebuild-biff");
    assert!(p.actions[0].requires_confirmation);
    let mut fake = p.clone();
    fake.actions[0].requires_confirmation = false;
    fake.actions[0].risk = client::Risk::Low;
    assert_eq!(
        job.execute(submitted(&fake), &out, &|_| {})
            .unwrap_err()
            .code,
        Code::InvalidPlan
    );
    let mut wrong = submitted(&p);
    wrong.confirmed_action_ids.push("other".into());
    assert_eq!(
        job.execute(wrong, &out, &|_| {}).unwrap_err().code,
        Code::InvalidPlan
    );
    for plan in [
        client::SubmittedPlan::Client(p.clone()),
        client::SubmittedPlan::Legacy(job.inspect()?.report.plan(xlfix::Scope::Repair)),
    ] {
        let error = job
            .execute(
                ExecuteRequest {
                    plan,
                    ..submitted(&p)
                },
                &out,
                &|_| {},
            )
            .unwrap_err();
        assert_eq!(error.code, Code::ConfirmationRequired);
        assert_eq!(error.recovery, client::Recovery::Confirm);
        assert!(!out.exists());
    }
    let mut request = submitted(&p);
    request.confirmed_action_ids.push(p.actions[0].id.clone());
    let result = job.execute(request, &out, &|_| {})?;
    assert_eq!(result.applied.actions, p.actions);
    Ok(())
}

#[test]
fn plan_identity_excludes_text_and_results_report_what_was_written() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let src = dir.path().join("test.xlsx");
    package(&src, SHEET, BROKEN, None)?;
    let out = dir.path().join("out.xlsx");
    let mut job = open_client(&src, &|_| {})?;
    let inspection = job.inspect()?;
    let mut plan = inspection.repair;
    assert_eq!(plan.actions.len(), 2);
    assert_eq!(plan.actions, inspection.optimize.actions);
    let mut invalid = plan.clone();
    invalid.actions.push(plan.actions[0].clone());
    assert_eq!(
        job.execute(submitted(&invalid), &out, &|_| {})
            .unwrap_err()
            .code,
        Code::DuplicateAction
    );
    invalid = plan.clone();
    invalid.actions[0].count += 1;
    assert_eq!(
        job.execute(submitted(&invalid), &out, &|_| {})
            .unwrap_err()
            .code,
        Code::InvalidPlan
    );
    invalid = plan.clone();
    invalid.protocol_version = "9".into();
    assert_eq!(
        job.execute(submitted(&invalid), &out, &|_| {})
            .unwrap_err()
            .code,
        Code::Protocol
    );
    assert!(!out.exists());
    plan.actions.truncate(1);
    let expected = plan.actions[0].clone();
    plan.actions[0].effect = "Localized text".into();
    let stages = RefCell::new(vec![]);
    let result = job.execute(submitted(&plan), &out, &|e| {
        stages.borrow_mut().push(e.stage)
    })?;
    assert_eq!(result.applied.actions, vec![expected]);
    assert!(result.partial);
    assert_eq!(
        result.repair_growth,
        result.output_bytes > result.input_bytes
    );
    assert_eq!(
        result.status,
        if result.repair_growth {
            Status::RepairGrowth
        } else {
            Status::Partial
        }
    );
    assert_eq!(result.output_bytes, out.metadata()?.len());
    let stages = stages.into_inner();
    assert!(stages.is_sorted());
    assert_eq!(stages.last(), Some(&Stage::Done));
    assert!(stages.contains(&Stage::Recheck) && stages.contains(&Stage::Write));
    assert_eq!(job.inspect().err().unwrap().code, Code::InvalidState);
    Ok(())
}

#[test]
fn no_findings_and_unselected_actions_are_distinct() -> Result<()> {
    let dir = tempfile::tempdir()?;
    for (i, (body, status)) in [("", Status::NoFindings), (BROKEN, Status::NotExecuted)]
        .into_iter()
        .enumerate()
    {
        let src = dir.path().join(format!("in{i}.xlsx"));
        package(&src, SHEET, body, None)?;
        let mut job = open_client(&src, &|_| {})?;
        let mut plan = job.inspect()?.repair;
        plan.actions.clear();
        let dest = dir.path().join(format!("out{i}.xlsx"));
        let result = job.execute(submitted(&plan), &dest, &|_| {})?;
        assert_eq!(result.status, status);
        assert!(result.copied_original);
        assert_eq!(fs::read(src)?, fs::read(dest)?);
    }
    Ok(())
}

#[test]
fn recheck_and_write_failures_leave_no_partial_file() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let src = dir.path().join("input.xlsx");
    let dest = dir.path().join("output.xlsx");
    package(&src, SHEET, BROKEN, None)?;
    let mut job = open_client(&src, &|_| {})?;
    let plan = job.inspect()?.repair;
    let failure = job.execute(submitted(&plan), &src, &|_| {}).unwrap_err();
    assert_eq!(failure.code, Code::OutputExists);
    fs::OpenOptions::new()
        .append(true)
        .open(&src)?
        .write_all(b"change")?;
    let failure = job.execute(submitted(&plan), &dest, &|_| {}).unwrap_err();
    assert_eq!(
        (failure.code, failure.stage),
        (Code::InputChanged, Stage::Recheck)
    );
    assert!(!dest.exists());
    package(&src, SHEET, BROKEN, None)?;
    let mut job = open_client(&src, &|_| {})?;
    let dest = dir.path().join("absent/out.xlsx");
    let failure = job.execute(submitted(&plan), &dest, &|_| {}).unwrap_err();
    assert_eq!((failure.code, failure.stage), (Code::Write, Stage::Write));
    assert!(!dest.exists());
    Ok(())
}

#[test]
fn native_json_envelope_has_a_separate_version_and_machine_readable_failures() -> Result<()> {
    let output = Command::new(env!("CARGO_BIN_EXE_xlfix"))
        .args(["client", "capabilities"])
        .output()?;
    let profile: Value = serde_json::from_slice(&output.stdout)?;
    assert_eq!(profile["protocol_version"], "0.2");
    assert_eq!(profile["engine_version"], client::ENGINE_VERSION);
    assert_eq!(
        profile["goals"],
        json!(["recovery", "startup", "style", "runtime", "size"])
    );
    assert_eq!(profile["rules"].as_array().unwrap().len(), 14);
    assert_eq!(profile["publication"], "new_file");
    let dir = tempfile::tempdir()?;
    let output = Command::new(env!("CARGO_BIN_EXE_xlfix"))
        .args(["client", "inspect"])
        .arg(dir.path().join("missing.xlsx"))
        .output()?;
    assert!(!output.status.success() && output.stdout.is_empty());
    let error: Value = serde_json::from_slice(&output.stderr)?;
    assert_eq!(
        error,
        json!({"protocol_version":"0.2","engine_version":client::ENGINE_VERSION,
        "code":"READ","stage":"inspect","recovery":"reanalyze"})
    );
    Ok(())
}
