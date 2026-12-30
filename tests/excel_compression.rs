use anyhow::Result;
use std::{
    fs::{self, File},
    io::{Read, Write},
    process::Command,
};
use xlfix::Plan;
use zip::{CompressionMethod, ZipArchive, ZipWriter, write::SimpleFileOptions};

#[test]
fn default_excel_profile_repairs_and_replays() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let source = dir.path().join("source.xlsx");
    let plan = dir.path().join("plan.json");
    let output = dir.path().join("out.xlsx");
    let again = dir.path().join("again.xlsx");
    let mut zip = ZipWriter::new(File::create(&source)?);
    let options = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
    let sheet = "xl/worksheets/sheet1.xml";
    let body = (1..=40000)
        .map(|i| format!(r#"<row r="{i}"><c r="A{i}"><v>{}</v></c></row>"#, i % 733))
        .collect::<String>();
    for (name, text) in [
        ("[Content_Types].xml", "<Types/>"),
        (
            "xl/workbook.xml",
            r#"<workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><sheets/><definedNames><definedName name="Broken">#REF!A1</definedName></definedNames></workbook>"#,
        ),
        ("xl/_rels/workbook.xml.rels", "<Relationships/>"),
        ("xl/styles.xml", "<styleSheet/>"),
        // Two eligible large XML members exercise parallel compression
        // on multicore hosts. Both streams must match the same reference.
        (sheet, &body),
        ("xl/worksheets/sheet2.xml", &body),
        ("customXml/测试.xml", "<item/>"),
        ("empty.bin", ""),
    ] {
        zip.start_file(name, options)?;
        zip.write_all(text.as_bytes())?;
    }
    zip.finish()?;
    let cli = || Command::new(env!("CARGO_BIN_EXE_xlfix"));
    let result = cli().arg("repair").arg(&source).arg(&output).output()?;
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    let p: Plan = serde_json::from_slice(&result.stdout)?;
    assert_eq!(p.actions.len(), 1);
    assert_eq!(p.actions[0].rule, "name-ref");
    assert!(
        serde_json::to_value(&p.policy)?
            .get("compression")
            .is_none()
    );
    assert!(output.metadata()?.len() < source.metadata()?.len());
    let file = fs::read(&output)?;
    assert_eq!(&file[4..14], &[20, 0, 6, 0, 8, 0, 0, 0, 33, 0]);
    let growth = 30 + "[Content_Types].xml".len();
    assert_eq!(
        &file[growth..growth + 8],
        &[0x20, 0xa2, 4, 2, 0x28, 0xa0, 0, 2]
    );
    let mut a = ZipArchive::new(File::open(&source)?)?;
    let mut b = ZipArchive::new(File::open(&output)?)?;
    assert!(a.file_names().eq(b.file_names()));
    for i in 0..a.len() {
        let mut left = vec![];
        let mut right = vec![];
        a.by_index(i)?.read_to_end(&mut left)?;
        b.by_index(i)?.read_to_end(&mut right)?;
        if a.by_index_raw(i)?.name() == "xl/workbook.xml" {
            left = String::from_utf8(left)?
                .replace("#REF!A1", "#REF!")
                .into_bytes();
        }
        assert_eq!(left, right);
    }
    // Independent stock zlib + deflateTune reference, spanning several
    // input and output buffers. Changing level or flush boundaries fails.
    let mut compressed = vec![];
    b.by_index_raw(b.index_for_name(sheet).unwrap())?
        .read_to_end(&mut compressed)?;
    let mut second_stream = Vec::new();
    b.by_index_raw(b.index_for_name("xl/worksheets/sheet2.xml").unwrap())?
        .read_to_end(&mut second_stream)?;
    assert_eq!(compressed, second_stream);
    assert_eq!(compressed.len(), 324125);
    assert_eq!(crc32fast::hash(&compressed), 0xbd2df9d7);
    assert!(compressed.ends_with(&[0, 0, 255, 255, 3, 0]));
    fs::write(&plan, &result.stdout)?;
    let applied = cli()
        .arg("apply")
        .arg(&source)
        .arg(&plan)
        .arg(&again)
        .output()?;
    assert!(applied.status.success());
    assert_eq!(fs::read(&output)?, fs::read(&again)?);
    let native = dir.path().join("native.xlsx");
    let second = cli().arg("repair").arg(&output).arg(&native).output()?;
    assert!(second.status.success());
    assert!(
        serde_json::from_slice::<Plan>(&second.stdout)?
            .actions
            .is_empty()
    );
    let stages = String::from_utf8(second.stderr)?;
    for stage in ["size-fallback", "seal", "write"] {
        assert!(!stages.contains(&format!(r#""stage":"{stage}""#)));
    }
    assert_eq!(fs::read(native)?, fs::read(output)?);
    Ok(())
}

#[test]
fn compression_flag_and_old_plan_policy_are_rejected() -> Result<()> {
    let cli = || Command::new(env!("CARGO_BIN_EXE_xlfix"));
    assert!(!String::from_utf8(cli().arg("--help").output()?.stdout)?.contains("--compression"));
    let dir = tempfile::tempdir()?;
    let src = dir.path().join("empty.xlsx");
    let mut zip = ZipWriter::new(File::create(&src)?);
    zip.start_file("xl/workbook.xml", SimpleFileOptions::default())?;
    zip.write_all(b"<workbook/>")?;
    zip.finish()?;
    let plan = cli().arg("plan").arg(&src).arg("repair").output()?;
    assert!(plan.status.success());
    let mut old: serde_json::Value = serde_json::from_slice(&plan.stdout)?;
    let file = dir.path().join("old.json");
    let out = dir.path().join("out.xlsx");
    for mode in ["fast", "balanced", "small", "excel"] {
        for cmd in ["repair", "optimize", "plan"] {
            let mut c = cli();
            c.arg(cmd).arg(&src);
            if cmd == "plan" {
                c.arg("repair");
            } else {
                c.arg(&out);
            }
            assert!(!c.args(["--compression", mode]).output()?.status.success());
        }
        old["policy"]["compression"] = mode.into();
        fs::write(&file, serde_json::to_vec(&old)?)?;
        let r = cli().arg("apply").arg(&src).arg(&file).arg(&out).output()?;
        assert!(!r.status.success());
        assert!(String::from_utf8(r.stderr)?.contains("regenerate"));
        assert!(!out.exists());
    }
    Ok(())
}
