//! Bounded preflight for the versioned API. Original paths remain v0.1 compatible.
use super::{Code, Failure, Limits, Stage};
use crate::{Sink, emit, platform::File};
use anyhow::{Result, ensure};
use std::io::{Read, Seek, SeekFrom};
use zip::ZipArchive;

fn err(code: Code) -> Failure {
    code.at(Stage::Inspect)
}

// The client already inflates every part and visits every workbook tag.
// Observers get no file handle, cannot short-circuit validation and never
// decide whether an input or an action is accepted. Native callers use ().
pub(super) trait Observer {
    fn start(&mut self, _size: u64) {}
    fn part(&mut self, _path: &str, _size: u64, _compressed: u64) {}
    fn chunk(&mut self, _data: &[u8]) {}
    fn finish_part(&mut self) {}
    fn workbook(&mut self, _depth: usize, _tag: &quick_xml::events::BytesStart<'_>) {}
}

impl Observer for () {}

pub(super) fn inspect(
    file: &mut File,
    extension: &str,
    limits: &Limits,
    s: &Sink,
    observer: &mut impl Observer,
) -> super::Result<()> {
    web_step!(Format);
    let size = file.size().map_err(|_| err(Code::Read))?;
    if size > limits.input_bytes {
        return Err(err(Code::TooLarge));
    }
    if size < 8 {
        return Err(err(Code::Corrupt));
    }
    let mut magic = [0; 8];
    file.rewind()
        .and_then(|_| file.read_exact(&mut magic))
        .and_then(|_| file.rewind())
        .map_err(|_| err(Code::Read))?;
    let (format, result) = if magic.starts_with(b"PK\x03\x04") {
        ("xlsx", package(file, size, limits, s, observer))
    } else if magic == [0xd0, 0xcf, 0x11, 0xe0, 0xa1, 0xb1, 0x1a, 0xe1] {
        web_step!(BiffContainer);
        ("xls", crate::biff::inspect_container(file))
    } else {
        return Err(err(if magic.starts_with(b"PK") {
            Code::Corrupt
        } else {
            Code::UnsupportedFormat
        }));
    };
    result.map_err(|e| {
        e.downcast::<Failure>()
            .unwrap_or_else(|_| err(Code::Corrupt))
    })?;
    if !extension.eq_ignore_ascii_case(format) {
        return Err(err(Code::FormatMismatch));
    }
    file.rewind().map_err(|_| err(Code::Read))
}

// Bound directory allocation before the ZIP library constructs its index.
// ZIP64 local sizes are allowed. A ZIP64 directory is outside the v0.2 input profile.
fn directory(f: &mut File, size: u64, limits: &Limits) -> Result<usize> {
    let mut tail = vec![0; size.min(65535 + 22) as usize];
    f.seek(SeekFrom::End(-(tail.len() as i64)))?;
    f.read_exact(&mut tail)?;
    let word = |b: &[u8]| u16::from_le_bytes([b[0], b[1]]) as usize;
    let at = tail
        .windows(22)
        .enumerate()
        .rev()
        .find(|(i, h)| h.starts_with(b"PK\x05\x06") && i + 22 + word(&h[20..]) == tail.len())
        .map(|(i, _)| i)
        .ok_or(err(Code::Corrupt))?;
    let h = &tail[at..];
    let count = word(&h[10..]);
    let bytes = u32::from_le_bytes(h[12..16].try_into()?) as u64;
    let start = u32::from_le_bytes(h[16..20].try_into()?) as u64;
    ensure!(
        count <= limits.parts && bytes <= limits.directory_bytes,
        err(Code::ZipLimit)
    );
    ensure!(
        count > 0
            && h[4..8] == [0; 4]
            && word(&h[8..]) == count
            && start + bytes == size - h.len() as u64,
        err(Code::Corrupt)
    );
    f.rewind()?;
    Ok(count)
}

fn package(
    f: &mut File,
    size: u64,
    limits: &Limits,
    s: &Sink,
    observer: &mut impl Observer,
) -> Result<()> {
    web_step!(ZipDirectory);
    let count = directory(f, size, limits)?;
    let mut z = ZipArchive::new(f)?;
    ensure!(z.len() == count, err(Code::Corrupt));
    let mut total = 0;
    let mut names = std::collections::HashSet::new();
    for i in 0..count {
        let part = z.by_index_raw(i)?;
        ensure!(!part.encrypted(), err(Code::Encrypted));
        let name = part.name().to_ascii_lowercase();
        ensure!(name.len() <= 1024, err(Code::ZipLimit));
        ensure!(
            !name.starts_with('/')
                && !name.contains('\\')
                && !name.split('/').any(|v| v == ".." || v == ".")
                && names.insert(name.clone()),
            err(Code::Corrupt)
        );
        ensure!(
            !name.starts_with("_xmlsignatures/") && !name.ends_with("vbaprojectsignature.bin"),
            err(Code::Signed)
        );
        ensure!(name != "xl/workbook.bin", err(Code::BinaryWorkbook));
        ensure!(!name.ends_with("vbaproject.bin"), err(Code::MacroEnabled));
        let n = part.size();
        ensure!(
            n <= limits.part_bytes
                && n <= part
                    .compressed_size()
                    .saturating_mul(limits.ratio)
                    .max(1 << 20),
            err(Code::ZipLimit)
        );
        total += n;
        ensure!(total <= limits.expanded_bytes, err(Code::ZipLimit));
        if name == "[content_types].xml" || name == "_rels/.rels" {
            ensure!(n <= limits.metadata_bytes, err(Code::ZipLimit));
        } else if name.ends_with(".rels")
            || (name.ends_with(".xml")
                && !name.starts_with("xl/worksheets/")
                && !name.starts_with("xl/externallinks/")
                && !matches!(
                    name.as_str(),
                    "xl/calcchain.xml" | "xl/sharedstrings.xml" | "xl/styles.xml"
                ))
        {
            ensure!(n <= limits.xml_bytes, err(Code::ZipLimit));
        }
    }
    // Never trust the declared expanded length. Bound actual inflation and check the CRC
    // before a scanner can skip or reuse a member, including unmodified raw copies.
    let mut buffer = vec![0; 128 << 10];
    observer.start(total);
    emit(s, "inspect", "input", 0, count as u64, "parts");
    for i in 0..count {
        web_step!(ZipCrc);
        let mut part = z.by_index(i)?;
        let mut left = part.size();
        observer.part(part.name(), left, part.compressed_size());
        let mut crc = crc32fast::Hasher::new();
        loop {
            let max = (left + 1).min(buffer.len() as u64) as usize;
            let n = part.read(&mut buffer[..max])?;
            if n == 0 {
                break;
            }
            left = left.checked_sub(n as u64).ok_or(err(Code::ZipLimit))?;
            crc.update(&buffer[..n]);
            observer.chunk(&buffer[..n]);
            #[cfg(any(target_arch = "wasm32", feature = "client-diagnostics"))]
            if left >> 20 != (left + n as u64) >> 20 {
                super::trace::observe("zip-crc", part.size() - left, part.size());
            }
        }
        ensure!(
            left == 0 && crc.finalize() == part.crc32(),
            err(Code::Corrupt)
        );
        observer.finish_part();
        emit(s, "inspect", "input", (i + 1) as u64, count as u64, "parts");
    }
    web_step!(ZipMetadata);
    ensure!(
        z.index_for_name("[Content_Types].xml").is_some(),
        err(Code::UnsupportedFormat)
    );
    let mut xml = String::new();
    z.by_name("[Content_Types].xml")?.read_to_string(&mut xml)?;
    let parse = || roxmltree::ParsingOptions {
        nodes_limit: 32_768,
        ..Default::default()
    };
    let types = roxmltree::Document::parse_with_options(&xml, parse())?;
    let root = types.root_element();
    ensure!(
        root.has_tag_name((
            "http://schemas.openxmlformats.org/package/2006/content-types",
            "Types"
        )),
        err(Code::Corrupt)
    );
    let mut workbook = 0;
    for element in root.children().filter(|e| e.is_element()) {
        let mime = element
            .attribute("ContentType")
            .unwrap_or("")
            .to_ascii_lowercase();
        ensure!(
            !mime.contains("digital-signature") && !mime.contains("vbaprojectsignature"),
            err(Code::Signed)
        );
        ensure!(!mime.contains("sheet.binary"), err(Code::BinaryWorkbook));
        ensure!(
            !mime.contains("macroenabled") && !mime.contains("vbaproject"),
            err(Code::MacroEnabled)
        );
        if element.attribute("PartName") == Some("/xl/workbook.xml") {
            ensure!(
                element.has_tag_name("Override")
                    && mime
                        == "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml",
                err(Code::UnsupportedFormat)
            );
            workbook += 1;
        }
    }
    ensure!(
        workbook == 1 && z.index_for_name("xl/workbook.xml").is_some(),
        err(Code::UnsupportedFormat)
    );
    let mut rels = String::new();
    z.by_name("_rels/.rels")?.read_to_string(&mut rels)?;
    let rels = roxmltree::Document::parse_with_options(&rels, parse())?;
    ensure!(
        rels.root_element().has_tag_name((
            "http://schemas.openxmlformats.org/package/2006/relationships",
            "Relationships"
        )),
        err(Code::Corrupt)
    );
    let mut main = 0;
    for link in rels.root_element().children().filter(|e| e.is_element()) {
        let kind = link.attribute("Type").unwrap_or("");
        ensure!(!kind.contains("digital-signature"), err(Code::Signed));
        if kind
            == "http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument"
        {
            ensure!(link.has_tag_name("Relationship"), err(Code::Corrupt));
            ensure!(
                matches!(
                    link.attribute("Target"),
                    Some("xl/workbook.xml" | "/xl/workbook.xml")
                ) && link.attribute("TargetMode") != Some("External"),
                err(Code::UnsupportedFormat)
            );
            main += 1;
        }
    }
    ensure!(main == 1, err(Code::UnsupportedFormat));
    // The workbook has already passed the XML byte limit. Validate the whole tree
    // with a streaming reader instead of retaining a second DOM for large name tables.
    let input = z.by_name("xl/workbook.xml")?;
    let mut reader = quick_xml::NsReader::from_reader(std::io::BufReader::new(input));
    let mut buf = Vec::new();
    let mut depth = 0usize;
    let mut root_seen = false;
    loop {
        use quick_xml::events::Event;
        let (ns, event) = reader.read_resolved_event_into(&mut buf)?;
        match event {
            Event::Start(ref e) | Event::Empty(ref e) => {
                if depth == 0 {
                    ensure!(!root_seen, err(Code::Corrupt));
                    ensure!(
                        e.local_name().as_ref() == b"workbook"
                            && matches!(ns, quick_xml::name::ResolveResult::Bound(name)
                        if name.as_ref()==b"http://schemas.openxmlformats.org/spreadsheetml/2006/main"),
                        err(Code::UnsupportedFormat)
                    );
                    root_seen = true;
                }
                ensure!(depth < limits.workbook_depth, err(Code::ZipLimit));
                observer.workbook(depth, e);
                if matches!(event, Event::Start(_)) {
                    depth += 1;
                }
            }
            Event::End(_) => depth = depth.checked_sub(1).ok_or(err(Code::Corrupt))?,
            Event::Eof if depth == 0 && root_seen => break,
            Event::Decl(_) if !root_seen => (),
            Event::PI(_) | Event::Comment(_) => (),
            Event::Text(t) if depth > 0 || t.iter().all(u8::is_ascii_whitespace) => (),
            Event::CData(_) if depth > 0 => (),
            _ => return Err(err(Code::Corrupt).into()),
        }
        buf.clear();
    }
    Ok(())
}
