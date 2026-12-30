//! The parallel negative probe must have the same safety boundaries as a
//! full scan. Plan order follows the archive, never worker completion order.
use anyhow::Result;
use std::{
    cell::RefCell,
    collections::HashMap,
    fs::{self, File},
    io::{Read, Seek, SeekFrom, Write},
    path::Path,
};
use xlfix::{Scope, diagnose_for};
use zip::{CompressionMethod, ZipArchive, ZipWriter, write::SimpleFileOptions};

const MIB: usize = 1 << 20;
const CLEAN: &str = "xl/worksheets/clean.xml";
const FIRST: &str = "xl/worksheets/z.xml";
const SECOND: &str = "xl/worksheets/a.xml";
const THIRD: &str = "xl/worksheets/data.xml";

fn workbook(path: &Path) -> Result<()> {
    let mut z = ZipWriter::new(File::create(path)?);
    let deflate = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
    z.start_file("xl/workbook.xml", deflate)?;
    z.write_all(b"<workbook><definedNames><definedName name='Broken'>#REF!B2</definedName></definedNames></workbook>")?;
    for (name, size, body) in [
        (
            FIRST,
            MIB + 7,
            "<sheetData><row><c><f t='shared' si='0'> =A1=B2</f><v>1</v></c><c><f t='shared' si='0'/></c></row></sheetData>",
        ),
        (
            CLEAN,
            2 * MIB,
            "<sheetData><row><c><f>&quot;x&quot;</f></c></row></sheetData><pageSetup copies='2'/>",
        ),
        (
            SECOND,
            3 * MIB,
            "<pageSetup orientation='portrait' copies='&#48;'/>",
        ),
        (
            THIRD,
            2 * MIB,
            "<sheetData><row><c><f>&#x3D;3+4</f></c></row></sheetData><pageSetup copies='0'/>",
        ),
    ] {
        z.start_file(name, deflate)?;
        z.write_all(b"<worksheet>")?;
        z.write_all(&vec![b' '; size])?;
        z.write_all(body.as_bytes())?;
        z.write_all(b"</worksheet>")?;
    }
    z.finish()?;
    Ok(())
}

#[test]
fn deflated_sheets_keep_archive_order_and_confirm_only_suspect_nodes() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let input = dir.path().join("in.xlsx");
    let output = dir.path().join("out.xlsx");
    workbook(&input)?;
    let thread = std::thread::current().id();
    let progress = RefCell::new(HashMap::new());
    let a = diagnose_for(&input, Scope::Repair, &|e| {
        assert_eq!(thread, std::thread::current().id());
        if matches!(e.stage, "open-scan" | "open-xml") {
            let mut map = progress.borrow_mut();
            let last = map
                .entry((e.stage.to_owned(), e.object.to_owned()))
                .or_insert(0);
            assert!(*last < e.completed && e.completed <= e.total);
            *last = e.completed;
        }
    })?;
    let progress = progress.into_inner();
    assert!(progress.contains_key(&("open-scan".into(), CLEAN.into())));
    assert!(!progress.contains_key(&("open-xml".into(), CLEAN.into())));
    for name in [FIRST, SECOND, THIRD] {
        assert!(progress.contains_key(&("open-xml".into(), name.into())));
    }
    let p = a.report.plan(Scope::Repair);
    assert_eq!(
        p.actions
            .iter()
            .map(|a| (a.rule.as_str(), a.object.as_str()))
            .collect::<Vec<_>>(),
        [
            ("name-ref", "xl/workbook.xml"),
            ("formula", FIRST),
            ("copies", SECOND),
            ("formula", THIRD),
            ("copies", THIRD)
        ]
    );
    assert_eq!(
        diagnose_for(&input, Scope::Optimize, &|_| {})?
            .report
            .plan(Scope::Repair),
        p
    );
    a.execute(&p, &output, &|_| {})?;
    let mut before = ZipArchive::new(File::open(&input)?)?;
    let mut after = ZipArchive::new(File::open(&output)?)?;
    for name in [CLEAN, FIRST, SECOND, THIRD] {
        let mut raw = String::new();
        before.by_name(name)?.read_to_string(&mut raw)?;
        let mut result = String::new();
        after.by_name(name)?.read_to_string(&mut result)?;
        let expected = raw
            .replace(" =A1=B2", " A1=B2")
            .replace("&#x3D;3+4", "3+4")
            .replace("copies='&#48;'", "copies='1'")
            .replace("copies='0'", "copies='1'");
        assert!(result == expected, "unexpected change to {name}");
    }
    assert!(
        diagnose_for(&output, Scope::Repair, &|_| {})?
            .report
            .findings
            .is_empty()
    );
    Ok(())
}

#[test]
fn bad_crc_in_an_apparently_clean_deflated_sheet_is_rejected() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let input = dir.path().join("in.xlsx");
    workbook(&input)?;
    let mut data = fs::read(&input)?;
    let header = data
        .windows(4)
        .enumerate()
        .find_map(|(i, bytes)| {
            (bytes == b"PK\x01\x02" && data[i + 46..].starts_with(CLEAN.as_bytes())).then_some(i)
        })
        .unwrap();
    data[header + 16] ^= 1;
    fs::write(&input, data)?;
    let error = diagnose_for(&input, Scope::Repair, &|_| {})
        .err()
        .expect("bad member CRC");
    assert!(error.to_string().contains("CRC"), "{error}");
    Ok(())
}

#[test]
fn large_input_fingerprint_matches_serial_and_still_rejects_late_changes() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let input = dir.path().join("in.xlsx");
    let output = dir.path().join("out.xlsx");
    let mut zip = ZipWriter::new(File::create(&input)?);
    let stored = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
    zip.start_file("xl/workbook.xml", stored)?;
    zip.write_all(b"<workbook/>")?;
    zip.start_file("xl/media/item.bin", stored)?;
    zip.write_all(&vec![42; 8 * MIB + 17])?;
    zip.finish()?;
    let a = diagnose_for(&input, Scope::Repair, &|_| {})?;
    let p = a.report.plan(Scope::Repair);
    assert_eq!(
        p.blake3,
        blake3::hash(&fs::read(&input)?).to_hex().to_string()
    );
    let mut changed = File::options().write(true).open(&input)?;
    changed.seek(SeekFrom::Start(7 * MIB as u64))?;
    changed.write_all(&[99])?;
    drop(changed);
    let err = a.execute(&p, &output, &|_| {}).unwrap_err();
    assert!(err.to_string().contains("input changed"));
    assert!(!output.exists());
    Ok(())
}
