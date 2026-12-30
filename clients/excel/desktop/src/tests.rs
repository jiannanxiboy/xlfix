use crate::{
    engine::Book,
    protocol::{Command, FileInfo, Origin},
    session::{Effect, Session},
    storage::{Control, check_name},
};
use anyhow::Result;
use serde_json::{Value, json};
use std::time::{Duration, Instant};
use std::{
    fs::{self, File, OpenOptions},
    io::Write,
    os::windows::fs::OpenOptionsExt,
    path::{Path, PathBuf},
};
use tempfile::{TempDir, tempdir};
use xlfix_bridge::Request;
use xlfix_native::{
    DeadNames, Options, Scope,
    client::{self, ClientPlan, Code, Stage, Status},
};
use zip::{ZipWriter, write::SimpleFileOptions};

fn fixture() -> Result<(TempDir, PathBuf, PathBuf)> {
    let dir = tempdir()?;
    let src = dir.path().join("未修改 原件.xlsx");
    let out = dir.path().join("副本.xlsx");
    let mut zip = ZipWriter::new(File::create(&src)?);
    for (part, xml) in [
        (
            "[Content_Types].xml",
            r#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/></Types>"#,
        ),
        (
            "_rels/.rels",
            r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="r1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="xl/workbook.xml"/></Relationships>"#,
        ),
        (
            "xl/workbook.xml",
            r#"<workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><sheets><sheet xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" name="Sheet_TopSecret" sheetId="1" r:id="rS"/></sheets><definedNames><definedName name="Q">#REF!</definedName><definedName name="RemoveMe">#REF!</definedName><definedName name="Spare">1</definedName></definedNames></workbook>"#,
        ),
        (
            "xl/_rels/workbook.xml.rels",
            r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rS" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet1.xml"/></Relationships>"#,
        ),
        (
            "xl/worksheets/sheet1.xml",
            r#"<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><sheetData><row r="1"><c r="A1"><f>=3+4</f></c></row></sheetData><pageSetup copies="0"/></worksheet>"#,
        ),
    ] {
        zip.start_file(part, SimpleFileOptions::default())?;
        zip.write_all(xml.as_bytes())?;
    }
    zip.finish()?;
    Ok((dir, src, out))
}
fn inspect(path: &Path) -> (Book, Control, ClientPlan) {
    let control = Control::default();
    let (book, data) = Book::inspect(
        path.into(),
        path.metadata().unwrap().len(),
        control.clone(),
        &|_| {},
    )
    .unwrap();
    let report: Value = serde_json::from_str(data.get()).unwrap();
    assert!(report["performance"].is_object());
    assert_eq!(report["protocol_version"], client::PROTOCOL_VERSION);
    let plan: ClientPlan = serde_json::from_value(report["optimize"].clone()).unwrap();
    (book, control, plan)
}

fn options(singles: bool) -> Options {
    Options {
        scope: Scope::Optimize,
        goals: None,
        include: client::capabilities()
            .rules
            .into_iter()
            .filter(|r| r.rule.optional && r.format == "xlsx")
            .map(|r| r.rule.id.to_string())
            .collect(),
        dead_names: singles.then_some(DeadNames::Single),
    }
}

fn safe_request(book: &Book, plan: &ClientPlan) -> client::ExecuteRequest {
    let ids: Vec<_> = plan
        .actions
        .iter()
        .filter(|a| !a.requires_confirmation)
        .map(|a| a.id.clone())
        .collect();
    book.selection(false, &ids, vec![]).unwrap()
}

#[test]
fn preview_keeps_scopes_separate_and_empty_plan_copies_original() -> Result<()> {
    let (_dir, src, out) = fixture()?;
    let (mut book, _, plan) = inspect(&src);
    assert!(plan.actions.len() >= 2);
    assert!(book.selection(true, &[], vec![]).is_err());
    let regular: ClientPlan = serde_json::from_str(book.preview(options(false))?.get())?;
    let single: ClientPlan = serde_json::from_str(book.preview(options(true))?.get())?;
    let lossy = regular
        .actions
        .iter()
        .find(|a| a.rule == "dead-names")
        .unwrap()
        .id
        .clone();
    assert!(!single.actions.iter().any(|a| a.id == lossy));
    let ids = vec![lossy];
    book.selection(false, &ids, ids.clone())?;
    assert!(book.selection(true, &ids, ids.clone()).is_err());
    let mut repair = options(false);
    repair.include.clear();
    repair.scope = Scope::Repair;
    book.preview(repair)?;
    assert!(book.selection(false, &ids, ids.clone()).is_err());
    assert!(book.selection(true, &[], vec![]).is_err());
    let request = book.selection(false, &[], vec![])?;
    let result = book.execute(request, out.clone(), &|_| {})?;
    assert!(result.copied_original);
    assert_eq!(result.status, Status::NotExecuted);
    assert_eq!(fs::read(&out)?, fs::read(src)?);
    Ok(())
}

#[test]
fn execution_requires_exact_lossy_ids() -> Result<()> {
    let (_dir, src, out) = fixture()?;
    let (mut book, _, _) = inspect(&src);
    let plan: ClientPlan = serde_json::from_str(book.preview(options(false))?.get())?;
    let id = plan
        .actions
        .iter()
        .find(|a| a.requires_confirmation)
        .unwrap()
        .id
        .clone();
    let ids = vec![id.clone()];
    for (wanted, confirmed, code) in [
        (ids.clone(), vec![], Code::ConfirmationRequired),
        (ids.clone(), vec!["unknown".to_owned()], Code::InvalidPlan),
        (vec![], ids.clone(), Code::InvalidPlan),
        (
            vec![id.clone(), id.clone()],
            ids.clone(),
            Code::DuplicateAction,
        ),
        (ids.clone(), vec![id.clone(), id], Code::InvalidPlan),
        (vec!["unknown".into()], vec![], Code::InvalidPlan),
    ] {
        assert_eq!(
            book.selection(false, &wanted, confirmed).unwrap_err().code,
            code
        );
        assert!(!out.exists());
    }
    // Include the repair actions, as a pure size optimization on this tiny
    // fixture is allowed to fall back to the smaller, original file.
    let mut selected: Vec<_> = plan
        .actions
        .iter()
        .filter(|a| !a.requires_confirmation)
        .map(|a| a.id.clone())
        .collect();
    selected.extend(ids.clone());
    let request = book.selection(false, &selected, ids)?;
    let result = book.execute(request, out, &|_| {})?;
    assert!(
        result
            .applied
            .actions
            .iter()
            .any(|a| a.requires_confirmation)
    );
    Ok(())
}

#[test]
fn cancellation_before_commit_leaves_no_staging_file() -> Result<()> {
    let (dir, src, out) = fixture()?;
    let control = Control::default();
    assert!(control.cancel());
    assert!(Book::inspect(src.clone(), src.metadata()?.len(), control, &|_| {}).is_err());
    for stage in [Stage::Recheck, Stage::Write, Stage::Sync] {
        let (r, ctl, plan) = inspect(&src);
        let request = safe_request(&r, &plan);
        assert!(
            r.execute(request, out.clone(), &|p| if p.stage == stage {
                ctl.cancel();
            })
            .is_err()
        );
        assert!(ctl.cancelled());
        assert_eq!(fs::read_dir(dir.path())?.count(), 1);
    }
    let (r, ctl, plan) = inspect(&src);
    let request = safe_request(&r, &plan);
    r.execute(request, out.clone(), &|p| {
        if p.stage == Stage::Publish {
            assert!(!ctl.cancel());
        }
    })?;
    assert!(ctl.committing() && out.exists());
    Ok(())
}

#[test]
fn replacement_and_publication_race_never_overwrite_files() -> Result<()> {
    let (dir, src, out) = fixture()?;
    let before = fs::read(&src)?;
    let (r, _, plan) = inspect(&src);
    let request = safe_request(&r, &plan);
    fs::rename(&src, dir.path().join("moved.xlsx"))?;
    fs::write(&src, &before)?;
    assert_eq!(
        r.execute(request, out.clone(), &|_| {}).unwrap_err().code,
        Code::InputChanged
    );
    assert!(!out.exists());
    let (r, _, plan) = inspect(&src);
    let request = safe_request(&r, &plan);
    let err = r
        .execute(request, out.clone(), &|p| {
            if p.stage == Stage::Publish && p.completed == Some(0) {
                fs::write(&out, b"other writer").unwrap();
            }
        })
        .unwrap_err();
    assert_eq!(err.code, Code::Publish);
    assert_eq!(fs::read(&out)?, b"other writer");
    assert_eq!(fs::read(src)?, before);
    assert_eq!(fs::read_dir(dir.path())?.count(), 3);
    Ok(())
}

#[test]
fn readonly_input_and_exclusive_lock() -> Result<()> {
    let (_dir, src, out) = fixture()?;
    assert!(check_name(&src, "xlsx").is_err());
    assert!(check_name(&out.with_extension("xls"), "xlsx").is_err());
    assert!(check_name(&out.with_file_name("a:b.xlsx"), "xlsx").is_err());
    let handle = OpenOptions::new().read(true).share_mode(0).open(&src)?;
    let err = Book::inspect(
        src.clone(),
        src.metadata()?.len(),
        Control::default(),
        &|_| {},
    )
    .err()
    .unwrap();
    assert_eq!(err.code, Code::Read);
    assert!(!serde_json::to_string(&err)?.contains("原件.xlsx"));
    drop(handle);
    let original = src.metadata()?.permissions();
    let mut mode = original.clone();
    mode.set_readonly(true);
    fs::set_permissions(&src, mode)?;
    let (book, _, plan) = inspect(&src);
    let request = safe_request(&book, &plan);
    let result = book.execute(request, out.clone(), &|_| {});
    fs::set_permissions(&src, original)?;
    assert!(!result?.copied_original);
    let (book, _, plan) = inspect(&src);
    let request = safe_request(&book, &plan);
    assert_eq!(
        book.execute(request, out, &|_| {}).unwrap_err().code,
        Code::OutputExists
    );
    Ok(())
}

#[test]
#[ignore = "requires local sample/ and verified repaired/ files"]
fn compare_local_corpus() -> Result<()> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
    let dir = tempdir()?;
    let digest = |path: &Path| -> Result<_> {
        Ok(blake3::Hasher::new()
            .update_reader(File::open(path)?)?
            .finalize())
    };
    for line in fs::read_to_string(root.join("docs/repaired.csv"))?
        .lines()
        .skip(1)
    {
        let name = line.split(',').next().unwrap();
        let src = root.join("sample").join(name);
        let out = dir.path().join(name);
        let before = digest(&src)?;
        let (book, _, plan) = inspect(&src);
        // Only the two known default lossy repairs in the local regression corpus.
        let allowed = match name {
            "workbook5.xls" => "rebuild-biff",
            "workbook6.xlsx" => "control",
            _ => "",
        };
        let mut selected = Vec::new();
        let mut confirmed = Vec::new();
        for a in &plan.actions {
            if a.requires_confirmation {
                assert_eq!(a.rule, allowed);
                confirmed.push(a.id.clone());
            }
            selected.push(a.id.clone());
        }
        let request = book.selection(false, &selected, confirmed)?;
        let result = book.execute(request, out.clone(), &|_| {})?;
        assert_eq!(before, digest(&src)?);
        assert_eq!(
            digest(&out)?,
            digest(&root.join("repaired").join(name))?,
            "{name}"
        );
        eprintln!("{name} {:?} {} bytes", result.status, result.output_bytes);
    }
    Ok(())
}

fn messages(state: &mut Session) -> Vec<Value> {
    std::mem::take(&mut state.effects)
        .into_iter()
        .filter_map(|e| match e {
            Effect::Message(s) => Some(serde_json::from_str(&s).unwrap()),
            Effect::Fail => panic!("message serialization failed"),
            _ => None,
        })
        .collect()
}

fn wait(state: &mut Session) -> Vec<Value> {
    let start = Instant::now();
    while state.running() {
        assert!(start.elapsed() < Duration::from_secs(10));
        state.poll(false);
        std::thread::yield_now();
    }
    messages(state)
}

#[test]
fn command_schema_confines_files_and_issued_plans_to_the_native_side() -> Result<()> {
    for text in [
        r#"{"op":"pick","path":"secret.xlsx"}"#,
        r#"{"op":"drop","path":"secret.xlsx"}"#,
        r#"{"op":"reveal","url":"https://example.org"}"#,
        r#"{"op":"ready","protocol":"0.2"}"#,
        r#"{"op":"execute","ticket":1,"request":2,"singles":false,"selected":[],"confirmed":[],"path":"old.xlsx"}"#,
        r#"{"op":"preview","ticket":2,"request":3,"options":{"scope":"optimize","other":1}}"#,
        r#"{"op":"analyze","ticket":-1,"request":0}"#,
        r#"{"op":"unknown"}"#,
        &" ".repeat(client::REQUEST_BYTES + 1),
    ] {
        assert!(Command::parse(text).is_none());
    }
    for op in ["pick", "drop", "home", "reveal", "painted"] {
        assert!(Command::parse(&json!({"op":op}).to_string()).is_some());
    }
    let (_dir, src, _) = fixture()?;
    let file = FileInfo::from_request(
        4,
        Request::Snapshot {
            path: src.clone(),
            name: "书1".into(),
        },
    )
    .unwrap();
    assert!(file.folder().is_none() && file.origin == Origin::Snapshot);
    let wire = serde_json::to_string(&file)?;
    assert!(!wire.contains("原件"));
    assert!(!wire.contains("path\":"));
    assert!(wire.contains("书1.xlsx"));
    let dirty = FileInfo::from_request(
        5,
        Request::Saved {
            path: src.clone(),
            dirty: true,
        },
    )
    .unwrap();
    assert!(dirty.title("诊断完成").contains("未包含当前未保存的改动"));
    assert_eq!(dirty.folder(), src.parent());
    for (ext, code) in [
        ("xlSb", "BINARY_WORKBOOK"),
        ("xlsm", "MACRO_ENABLED"),
        ("exe", "UNSUPPORTED_FORMAT"),
    ] {
        assert_eq!(
            FileInfo::open(6, src.with_extension(ext), Origin::External, None).err(),
            Some(code)
        );
    }
    Ok(())
}

#[test]
fn declining_a_catalog_before_analyze_releases_the_worker() -> Result<()> {
    let (_dir, src, _) = fixture()?;
    let mut session = Session::default();
    session.ready();
    session.external(src.clone());
    assert_eq!(messages(&mut session)[0]["file"]["ticket"], 1);
    session.handle(Command::Release { ticket: 1 });
    assert!(wait(&mut session).is_empty());
    session.external(src);
    assert_eq!(messages(&mut session)[0]["file"]["ticket"], 2);
    session.handle(Command::Analyze {
        ticket: 2,
        request: 2,
    });
    assert_eq!(wait(&mut session).last().unwrap()["kind"], "ok");
    Ok(())
}

#[test]
fn session_handshake_replay_cancellation_and_result_lifetime() -> Result<()> {
    let (_dir, src, dest) = fixture()?;
    let mut state = Session::default();
    state.external(src.clone());
    assert!(state.running());
    state.poll(false);
    assert!(messages(&mut state).is_empty());
    state.ready();
    let selected = messages(&mut state).pop().unwrap();
    assert_eq!(selected["file"]["catalog"]["publication"], "new_file");
    let analyze = || Command::Analyze {
        ticket: 1,
        request: 2,
    };
    state.handle(analyze());
    let events = wait(&mut state);
    assert!(events.iter().any(|e| e["kind"] == "trace"));
    assert!(events.iter().any(|e| e["kind"] == "progress"));
    assert!(events.iter().all(|e| e["ticket"] == 1 && e["request"] == 2));
    let data = &events.last().unwrap()["data"];
    assert!(data["performance"].is_object());
    assert_eq!(data["report"]["format"], "xlsx");
    state.handle(analyze());
    assert!(!state.running() && messages(&mut state).is_empty());
    state.handle(Command::Preview {
        ticket: 1,
        request: 3,
        options: options(false),
    });
    let preview = wait(&mut state).pop().unwrap();
    assert!(preview["data"]["actions"].is_array());
    state.handle(Command::Preview {
        ticket: 1,
        request: 4,
        options: options(true),
    });
    let single = wait(&mut state).pop().unwrap();
    assert_eq!(single["data"]["policy"]["dead_names"], "single");
    let save = |request| Command::Execute {
        ticket: 1,
        request,
        singles: false,
        selected: vec![],
        confirmed: vec![],
    };
    state.handle(save(5));
    assert!(state.saving().is_some());
    state.save(Ok(None));
    let dismissed = messages(&mut state).pop().unwrap();
    assert_eq!(dismissed["kind"], "ok");
    assert!(dismissed["data"].is_null());
    state.handle(save(6));
    state.save(Ok(Some(src.clone())));
    let conflict = messages(&mut state).pop().unwrap();
    assert_eq!(conflict["picker"], true);
    assert_eq!(conflict["error"]["code"], "OUTPUT_EXISTS");
    assert_eq!(conflict["error"]["recovery"], "choose_destination");
    state.handle(save(7));
    state.save(Ok(Some(dest.clone())));
    let done = wait(&mut state).pop().unwrap();
    assert_eq!(done["data"]["saved"], "副本.xlsx");
    assert_eq!(done["data"]["data"]["copied_original"], true);
    assert_eq!(fs::read(&src)?, fs::read(&dest)?);
    state.handle(Command::Release { ticket: 1 });
    assert_eq!(state.output, Some(dest));
    state.handle(Command::Home {});
    assert!(state.output.is_none());
    state.external(src.clone());
    state.handle(Command::Release { ticket: 1 });
    state.handle(save(8));
    assert!(state.saving().is_none());
    state.handle(Command::Analyze {
        ticket: 2,
        request: 2,
    });
    state.handle(Command::Cancel { ticket: 2 });
    let cancelled = wait(&mut state).pop().unwrap();
    assert_eq!(cancelled["error"]["code"], "CANCELLED");
    // Optional reproducible inputs for the headless page contract test.
    // Only a synthetic workbook and its session messages are written here.
    if let Some(path) = std::env::var_os("XLFIX_TEST_TRANSCRIPT") {
        let transcript = json!({ "selected":selected, "events":events, "regular":preview, "single":single,
            "dismissed":dismissed, "conflict":conflict, "done":done, "cancelled":cancelled });
        // The browser comparison processes these exact synthetic bytes.
        fs::copy(&src, PathBuf::from(&path).with_extension("xlsx"))?;
        let (mut book, _, _) = inspect(&src);
        let plan: ClientPlan = serde_json::from_str(book.preview(options(false))?.get())?;
        let selected = plan
            .actions
            .iter()
            .filter(|a| matches!(a.rule.as_str(), "formula" | "copies"));
        let ids: Vec<_> = selected.clone().map(|a| a.id.clone()).collect();
        assert_eq!(ids.len(), 2);
        let confirmed = selected
            .filter(|a| a.requires_confirmation)
            .map(|a| a.id.clone())
            .collect();
        let request = book.selection(false, &ids, confirmed)?;
        let result = book.execute(
            request,
            PathBuf::from(&path).with_extension("native.xlsx"),
            &|_| {},
        )?;
        assert!(matches!(
            result.status,
            Status::Applied | Status::RepairGrowth
        ));
        assert_eq!(result.applied.actions.len(), 2);
        fs::write(path, serde_json::to_vec(&transcript)?)?;
    }
    Ok(())
}
