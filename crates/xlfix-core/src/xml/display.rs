//! Best-effort local labels for client inspection. Never follow external
//! relationships. Missing/ambiguous metadata cannot change the repair plan.
use super::{
    Archive, Book, WB,
    relationships::{rels_path, resolve},
    shared,
};
use crate::{
    Diagnosis,
    client::{Display, ObjectInfo, label},
    platform::File,
};
use quick_xml::{
    Reader,
    events::{BytesStart, Event},
};
use std::{
    collections::{HashMap, HashSet},
    io::{BufReader, Read},
};

const METADATA: u64 = 2 << 20;
const LINK_HEADER: u64 = 64 << 10;

fn attr(node: &BytesStart<'_>, key: &[u8]) -> Option<String> {
    let a = node
        .attributes()
        .flatten()
        .find(|a| a.key.local_name().as_ref() == key)?;
    Some(a.unescape_value().ok()?.into_owned())
}

fn sheet_names(z: &mut Archive<'_>) -> Option<HashMap<String, String>> {
    let mut by_id = HashMap::new();
    let mut reader = Reader::from_reader(BufReader::new(z.by_name(WB).ok()?.take(METADATA)));
    let mut buffer = Vec::new();
    let mut in_sheets = false;
    loop {
        buffer.clear();
        match reader.read_event_into(&mut buffer).ok()? {
            Event::Start(e) if e.local_name().as_ref() == b"sheets" => in_sheets = true,
            Event::End(e) if e.local_name().as_ref() == b"sheets" => break,
            Event::Start(e) | Event::Empty(e)
                if in_sheets && e.local_name().as_ref() == b"sheet" =>
            {
                if let (Some(id), Some(name)) = (attr(&e, b"id"), attr(&e, b"name").and_then(label))
                    && (by_id.len() >= 4096 || by_id.insert(id, name).is_some())
                {
                    return None;
                }
            }
            Event::Eof => return None,
            _ => {}
        }
    }
    drop(reader);
    let mut rels = z.by_name("xl/_rels/workbook.xml.rels").ok()?;
    if rels.size() > METADATA {
        return None;
    }
    let mut xml = String::new();
    rels.read_to_string(&mut xml).ok()?;
    let doc = roxmltree::Document::parse(&xml).ok()?;
    worksheet_paths(&doc, by_id)
}

// Share the same internal-only relationship and ambiguity checks with the
// performance observer. Neither caller needs to follow external targets.
pub(crate) fn worksheet_paths<T>(
    doc: &roxmltree::Document<'_>,
    mut by_id: HashMap<String, T>,
) -> Option<HashMap<String, T>> {
    let mut seen = HashSet::new();
    let mut names = HashMap::new();
    for rel in doc
        .root_element()
        .children()
        .filter(|n| n.has_tag_name("Relationship"))
    {
        if !seen.insert(rel.attribute("Id")?) {
            return None;
        }
        if rel.attribute("TargetMode").unwrap_or("Internal") == "Internal"
            && rel.attribute("Type")?.ends_with("/worksheet")
            && let Some(name) = by_id.remove(rel.attribute("Id")?)
            && let Some(path) = resolve("xl", rel.attribute("Target")?)
            && names.insert(path, name).is_some()
        {
            return None;
        }
    }
    Some(names)
}

fn external_id(z: &mut Archive<'_>, part: &str) -> Option<String> {
    let mut reader = Reader::from_reader(BufReader::new(z.by_name(part).ok()?.take(LINK_HEADER)));
    let mut buffer = Vec::new();
    loop {
        buffer.clear();
        match reader.read_event_into(&mut buffer).ok()? {
            Event::Start(e) | Event::Empty(e) if e.local_name().as_ref() == b"externalBook" => {
                return attr(&e, b"id");
            }
            Event::Eof => return None,
            _ => {}
        }
    }
}

// Split URI parameters before decoding, and remove encoded separators too.
// Hosts, directory names, credentials, query strings and fragments stay local.
fn file_name(target: &str) -> Option<String> {
    let raw = target.split(['?', '#']).next()?;
    if raw.len() > 8192
        || raw.split_once("://").is_some_and(|(_, s)| !s.contains('/'))
        || raw.strip_prefix("//").is_some_and(|s| !s.contains('/'))
    {
        return None;
    }
    let mut bytes = Vec::new();
    let mut input = raw.bytes();
    while let Some(c) = input.next() {
        bytes.push(if c == b'%' {
            let hi = char::from(input.next()?).to_digit(16)?;
            let lo = char::from(input.next()?).to_digit(16)?;
            (hi * 16 + lo) as u8
        } else {
            c
        });
    }
    let decoded = String::from_utf8(bytes).ok()?;
    let base = decoded.rsplit(['/', '\\']).next()?;
    if base.contains([':', '?', '#', '@', '%']) || matches!(base, "." | "..") {
        return None;
    }
    label(base.to_owned())
}

fn link_name(z: &mut Archive<'_>, part: &str) -> Option<String> {
    let id = external_id(z, part)?;
    let mut file = z.by_name(&rels_path(part)).ok()?;
    if file.size() > LINK_HEADER {
        return None;
    }
    let mut xml = String::new();
    file.read_to_string(&mut xml).ok()?;
    let doc = roxmltree::Document::parse(&xml).ok()?;
    let mut nodes = doc
        .root_element()
        .children()
        .filter(|e| e.attribute("Id") == Some(id.as_str()));
    let node = nodes.next()?;
    if nodes.next().is_some()
        || !node.has_tag_name("Relationship")
        || node.attribute("TargetMode")? != "External"
        || !node.attribute("Type")?.ends_with("/externalLinkPath")
    {
        return None;
    }
    file_name(node.attribute("Target")?)
}

impl Book {
    pub(crate) fn display(&self, file: &mut File, report: &Diagnosis) -> Display {
        let mut result = Display::new();
        let items = report.findings.iter().chain(&report.optional);
        let has_sheets = items
            .clone()
            .any(|f| f.object.starts_with("xl/worksheets/"));
        if !has_sheets
            && !items
                .clone()
                .any(|f| f.object.starts_with("xl/externalLinks/"))
        {
            return result;
        }
        let mut archive = shared::open(file).ok();
        let mut names = archive
            .as_mut()
            .filter(|_| has_sheets)
            .and_then(sheet_names)
            .unwrap_or_default();
        for item in items {
            let path = &item.object;
            if result.contains_key(path) {
                continue;
            }
            let name = if path.starts_with("xl/externalLinks/") {
                archive.as_mut().and_then(|z| link_name(z, path))
            } else {
                names.remove(path)
            };
            let (blank_range, formats_reset) =
                self.blanks.get(path).map(|patch| patch.display()).unzip();
            if name.is_some() || blank_range.is_some() {
                result.insert(
                    path.clone(),
                    ObjectInfo {
                        label: name,
                        blank_range,
                        formats_reset,
                    },
                );
            }
        }
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn display_only_basename() {
        for (input, expected) in [
            (
                "https://u:p@host/x/%E6%98%8E%E7%BB%86.xlsx?key=secret#x",
                "明细.xlsx",
            ),
            (r"file:///C:\private\My%20Data.xls", "My Data.xls"),
            ("../path%2Fsource.xlsx", "source.xlsx"),
        ] {
            assert_eq!(file_name(input).as_deref(), Some(expected));
        }
        for bad in [
            "https://host?secret",
            "file:///dir/",
            "a%2",
            "%00.xls",
            "a%EF%FF",
        ] {
            assert_eq!(file_name(bad), None);
        }
    }
}
