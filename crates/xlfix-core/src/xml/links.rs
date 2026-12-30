use super::{
    Archive, LONG, blocks,
    relationships::{read, resolve, targets},
};
use crate::{Diagnosis, Sink, emit, rules};
use anyhow::Result;
use quick_xml::{Reader, escape::unescape, events::Event};
use regex::Regex;
use std::collections::{HashMap, HashSet};
use std::io::{BufRead, Read};
use std::ops::Range;

#[derive(Default)]
pub(super) struct Titles {
    pub count: usize,
    pub long: usize,
    pub suffix: Option<Range<usize>>,
}

// Only the suffix of the verified attribute is removed. Keep original byte
// offsets so this edit also composes with streaming sheetData deletions.
pub(super) fn titles(mut input: impl BufRead) -> Result<Titles> {
    // Reader positions exclude the UTF-8 BOM, archive edits include it.
    let base = if input.fill_buf()?.starts_with(b"\xef\xbb\xbf") {
        3
    } else {
        0
    };
    let mut reader = Reader::from_reader(input);
    let mut buf = Vec::new();
    let mut stack = Vec::new();
    reader.config_mut().trim_text_start = true;
    let mut result = Titles::default();
    let mut collision = false;
    let expected = format!(r#"sheetName val="{LONG}""#);
    loop {
        buf.clear();
        let event = reader.read_event_into(&mut buf)?;
        match &event {
            Event::Start(e) | Event::Empty(e) => {
                let name = e.local_name();
                if name.as_ref() == b"sheetDataSet" && result.suffix.is_none() {
                    // No repair candidate. Cache contents can be arbitrarily large.
                    return Ok(result);
                }
                if name.as_ref() == b"sheetName"
                    && matches!(
                        stack.as_slice(),
                        ["externalLink", "externalBook", "sheetNames"]
                            | ["externalBook", "sheetNames"]
                    )
                {
                    let Some(val) = e.try_get_attribute("val")? else {
                        return Ok(Titles::default());
                    };
                    let title = val.unescape_value()?;
                    result.count += 1;
                    collision |= title.eq_ignore_ascii_case(&LONG[..31]);
                    if title.len() > 31 && title.encode_utf16().count() > 31 {
                        result.long += 1;
                        if title == LONG
                            && matches!(event, Event::Empty(_))
                            && e.as_ref() == expected.as_bytes()
                        {
                            let end = base + reader.buffer_position() as usize - b"\"/>".len();
                            result.suffix = Some(end - LONG.len() + 31..end);
                        }
                    }
                }
                if matches!(event, Event::Start(_)) {
                    stack.push(match name.as_ref() {
                        b"externalLink" => "externalLink",
                        b"externalBook" => "externalBook",
                        b"sheetNames" => "sheetNames",
                        _ => "",
                    });
                }
            }
            Event::End(_) => {
                stack.pop();
            }
            Event::Eof => {
                if collision || result.long != 1 || !stack.is_empty() {
                    result.suffix = None;
                }
                return Ok(result);
            }
            _ => (),
        }
    }
}

// Keep only the ordering needed to resolve [id] after the reference pass.
pub(super) fn order(w: &str) -> Result<Option<Vec<String>>> {
    let pattern = Regex::new(r#"<externalReference r:id="([^"]+)"/>"#)?;
    let ids: Vec<_> = pattern.captures_iter(w).map(|m| m[1].to_owned()).collect();
    Ok((ids.len() == w.matches("<externalReference ").count()).then_some(ids))
}
pub(super) struct References {
    titles: HashMap<usize, HashSet<String>>,
    unsafe_ids: HashSet<usize>,
    pattern: Regex,
    ambiguous: bool,
}
impl References {
    pub(super) fn new() -> Result<Self> {
        Ok(Self {
            titles: HashMap::new(),
            unsafe_ids: HashSet::new(),
            pattern: Regex::new(r"\[([1-9][0-9]{0,4})\]")?,
            ambiguous: false,
        })
    }
    pub(super) fn inspect(&mut self, text: &str) {
        if self.ambiguous || (!text.as_bytes().contains(&b'[') && !text.contains("&#")) {
            return;
        }
        // CDATA can split an ID and its contents must not be entity-decoded.
        if text.contains("<![CDATA[") {
            self.ambiguous = true;
            return;
        }
        // A numeric character reference can encode any part of [id]Title!.
        // Never use a partial reference set to authorize cache deletion.
        let Ok(text) = unescape(text) else {
            self.ambiguous = true;
            return;
        };
        for m in self.pattern.captures_iter(&text) {
            let id = m[1].parse::<usize>().unwrap();
            let token = m.get(0).unwrap();
            let rest = &text[token.end()..];
            let end = memchr::memchr3(b'!', b'<', b'>', &rest.as_bytes()[..rest.len().min(160)]);
            let Some(k) = end.filter(|&k| rest.as_bytes()[k] == b'!') else {
                self.unsafe_ids.insert(id);
                continue;
            };
            // The first ! may be part of a quoted sheet title.
            if text[..token.start()].ends_with('\'') && !rest[..k].ends_with('\'') {
                self.unsafe_ids.insert(id);
                continue;
            }
            let title = rest[..k]
                .strip_suffix('\'')
                .unwrap_or(&rest[..k])
                .replace("''", "'");
            if title.is_empty() || title.contains([':', '[', ']']) {
                self.unsafe_ids.insert(id);
                continue;
            }
            self.titles.entry(id).or_default().insert(title);
        }
    }
    pub(super) fn analyze(
        self,
        z: &mut Archive<'_>,
        indexes: &[String],
        counts: &HashMap<&str, usize>,
        patches: &mut HashMap<String, Patch>,
        d: &mut Diagnosis,
        s: &Sink,
    ) -> Result<()> {
        let targets = targets(z, "xl/_rels/workbook.xml.rels", "externalLink")?;
        if self.ambiguous || indexes.len() != targets.len() {
            return Ok(());
        }
        // Two IDs resolving to one cache would give us two different sets
        // of references for the same bytes. Never compact either in isolation.
        let mut rels = HashMap::new();
        let mut paths = HashSet::new();
        for (id, target) in targets {
            let Some(path) = resolve("xl", &target) else {
                return Ok(());
            };
            if !paths.insert(path.clone()) || rels.insert(id, path).is_some() {
                return Ok(());
            }
        }
        if indexes.iter().collect::<HashSet<_>>().len() != indexes.len()
            || indexes.iter().any(|id| !rels.contains_key(id))
        {
            return Ok(());
        }
        let mut budget = blocks::LIMIT;
        let mut total = 0;
        for (i, id) in indexes.iter().enumerate() {
            web_step!(LinkCache);
            let path = rels.remove(id).unwrap();
            if !path.starts_with("xl/externalLinks/") || z.index_for_name(&path).is_none() {
                continue;
            }
            emit(
                s,
                "link-cache",
                &path,
                i as u64,
                indexes.len() as u64,
                "parts",
            );
            // Reuse the reference pass for small and unreferenced caches.
            let mut xml = None;
            let count = match counts.get(path.as_str()) {
                Some(&n) => n,
                None => xml.insert(read(z, &path)?).matches("<sheetName ").count(),
            };
            total += count;
            if count < MIN_TITLES || self.unsafe_ids.contains(&(i + 1)) {
                continue;
            }
            let Some(used) = self.titles.get(&(i + 1)) else {
                continue;
            };
            let mut input = z.by_name(&path)?;
            let size = input.size();
            let mut cache = Cache {
                protected: patches
                    .get(&path)
                    .and_then(|p| p.title.as_ref())
                    .map(|r| r.start),
                ..Cache::default()
            };
            if size > budget || cache.protected.is_some() {
                xml = None;
                blocks::visit(&mut input, size, &path, "link-read", s, |base, text| {
                    cache.inspect(base, text, used);
                    Ok(())
                })?;
            } else {
                let text = xml.get_or_insert_default();
                if text.is_empty() {
                    input.read_to_string(text)?;
                }
                cache.inspect(0, text, used);
            }
            let Some((retained, edits)) = cache.finish(count, used) else {
                continue;
            };
            let patch = if let Some(text) = xml {
                let mut bytes = Vec::new();
                blocks::rewrite(
                    &mut text.as_bytes(),
                    size,
                    &mut bytes,
                    &path,
                    edits.iter().map(|(r, n)| (r, *n)),
                    &|_| {},
                )?;
                budget = budget.saturating_sub(bytes.len() as u64);
                Compact::Bytes(bytes)
            } else {
                Compact::Edits(edits)
            };
            d.add(
                rules::COMPACT_LINKS,
                &path,
                count - retained,
                "精简未发现直接引用的空外链表缓存，保留引用及刷新状态；动态引用需复核",
            );
            patches.entry(path).or_default().compact = Some(patch);
        }
        d.metrics.insert("external_cache_sheets".into(), total);
        emit(
            s,
            "link-cache",
            "externalLinks",
            indexes.len() as u64,
            indexes.len() as u64,
            "parts",
        );
        Ok(())
    }
}

pub(super) const MIN_TITLES: usize = 500;

type Edit = (Range<usize>, Option<usize>);
#[derive(Default)]
pub(super) struct Patch {
    pub title: Option<Range<usize>>,
    pub compact: Option<Compact>,
}

pub(super) enum Compact {
    Bytes(Vec<u8>),
    Edits(Vec<Edit>),
}

#[derive(Default, PartialEq)]
enum Phase {
    #[default]
    Prefix,
    Titles,
    Between,
    Rows,
    Body,
    Suffix,
    Invalid,
}

// Recognize only the two adjacent lists used by the existing rule. Retain
// offsets rather than cell data; a nonempty row must never be discarded.
#[derive(Default)]
struct Cache {
    phase: Phase,
    titles: Vec<(Range<usize>, bool)>,
    found: HashSet<String>,
    protected: Option<usize>,
    row: usize,
    retained: usize,
    removed: Vec<Edit>,
    rows: Vec<Edit>,
}
impl Cache {
    fn inspect(&mut self, mut pos: usize, text: &str, used: &HashSet<String>) {
        if self.phase == Phase::Invalid || text.contains("<definedName") {
            self.phase = Phase::Invalid;
            return;
        }
        for tag in text.split_inclusive('>') {
            if self.tag(pos, tag, used).is_none() {
                self.phase = Phase::Invalid;
                return;
            }
            pos += tag.len();
        }
    }
    fn tag(&mut self, pos: usize, tag: &str, used: &HashSet<String>) -> Option<()> {
        let trimmed = tag.trim_start_matches([' ', '\t', '\r', '\n']);
        let pos = pos + tag.len() - trimmed.len();
        let tag = trimmed;
        if tag.is_empty() {
            return Some(());
        }
        let range = pos..pos + tag.len();
        match self.phase {
            Phase::Prefix => {
                if tag.ends_with("<sheetNames>") {
                    self.phase = Phase::Titles;
                }
            }
            Phase::Titles if tag == "</sheetNames>" => self.phase = Phase::Between,
            Phase::Titles => {
                let title = tag
                    .strip_prefix("<sheetName val=\"")?
                    .strip_suffix("\"/>")?;
                if title.contains('"') {
                    return None;
                }
                let title = unescape(title).ok()?;
                let referenced = used.contains(title.as_ref());
                if referenced && !self.found.insert(title.into_owned()) {
                    return None;
                }
                let keep = referenced || self.protected.is_some_and(|p| range.contains(&p));
                self.titles.push((range, keep));
            }
            Phase::Between if tag == "<sheetDataSet>" => self.phase = Phase::Rows,
            Phase::Rows if tag == "</sheetDataSet>" => self.phase = Phase::Suffix,
            Phase::Rows => {
                const START: &str = "<sheetData sheetId=\"";
                let (digits, rest) = tag.strip_prefix(START)?.split_once('"')?;
                if !digits.bytes().all(|b| b.is_ascii_digit())
                    || digits.parse::<usize>().ok()? != self.row
                {
                    return None;
                }
                let (title, referenced) = self.titles.get(self.row)?;
                let rest = rest.strip_prefix(" refreshError=\"1\"").unwrap_or(rest);
                if rest == ">" {
                    self.phase = Phase::Body;
                } else if rest != "/>" {
                    return None;
                }
                if *referenced || rest == ">" {
                    if self.row != self.retained || digits.starts_with("0") && digits.len() > 1 {
                        let start = pos + START.len();
                        self.rows
                            .push((start..start + digits.len(), Some(self.retained)));
                    }
                    self.retained += 1;
                } else {
                    self.removed.push((title.clone(), None));
                    self.rows.push((range, None));
                }
                self.row += 1;
            }
            Phase::Body => {
                if tag.contains('\n') {
                    return None;
                }
                if tag.ends_with("</sheetData>") {
                    self.phase = Phase::Rows;
                }
            }
            Phase::Suffix => {}
            _ => return None,
        }
        Some(())
    }
    fn finish(mut self, count: usize, used: &HashSet<String>) -> Option<(usize, Vec<Edit>)> {
        if self.phase != Phase::Suffix
            || self.row != count
            || self.titles.len() != count
            || &self.found != used
            || self.retained >= count
        {
            return None;
        }
        self.removed.append(&mut self.rows);
        Some((self.retained, self.removed))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn title_offsets_include_the_bom_and_multibyte_prefix() -> Result<()> {
        for bom in ["", "\u{feff}"] {
            let xml = format!(
                r#"{bom}<externalBook><sheetNames><sheetName val="明细"/><sheetName val="{LONG}"/></sheetNames></externalBook>"#
            );
            let range = titles(xml.as_bytes())?.suffix.unwrap();
            assert_eq!(&xml[range], &LONG[31..]);
        }
        Ok(())
    }

    #[test]
    fn keep_referenced_and_nonempty_rows_across_blocks() -> Result<()> {
        let used = HashSet::from(["Used".to_string()]);
        let titles = r#"<sheetNames><sheetName val="Unused"/><sheetName val="Used"/><sheetName val="Data"/></sheetNames><sheetDataSet>"#;
        let rows = r#"<sheetData sheetId="0"/><sheetData sheetId="1" refreshError="1"/><sheetData sheetId="2">"#;
        let end = "<row/></sheetData></sheetDataSet>";
        let mut c = Cache::default();
        c.inspect(0, titles, &used);
        c.inspect(titles.len(), rows, &used);
        c.inspect(titles.len() + rows.len(), end, &used);
        let (kept, edits) = c.finish(3, &used).unwrap();
        assert_eq!(kept, 2);
        let src = format!("{titles}{rows}{end}");
        let mut out = Vec::new();
        blocks::rewrite(
            &mut src.as_bytes(),
            src.len() as u64,
            &mut out,
            "part",
            edits.iter().map(|(r, n)| (r, *n)),
            &|_| {},
        )?;
        assert_eq!(
            String::from_utf8(out)?,
            r#"<sheetNames><sheetName val="Used"/><sheetName val="Data"/></sheetNames><sheetDataSet><sheetData sheetId="0" refreshError="1"/><sheetData sheetId="1"><row/></sheetData></sheetDataSet>"#
        );
        for bad in [
            src.replace("sheetId=\"2\"", "sheetId=\"0\""),
            src.replace("Data\"/>", "Used\"/>"),
            format!("{src}<definedNames/>"),
        ] {
            let mut c = Cache::default();
            c.inspect(0, &bad, &used);
            assert!(c.finish(3, &used).is_none());
        }
        Ok(())
    }
}
