//! Write selected edits and reuse cached sheet data where possible.
mod excel;
use super::{Book, ONE, WB, blocks, links, names, relationships};
use crate::{File, Plan, Sink, emit, platform::Runtime, progress, rules};
use anyhow::{Context, Result};
pub(super) use excel::Encoded;
use std::{
    io::{Read, Seek, Write},
    ops::Range,
};
use zip::{ZipArchive, read::ZipFile};

// Bounded by uncompressed bytes across all selected sheets. Once a
// sheet overflows, never restart its cache in the middle of a row.
#[derive(Default)]
pub(super) struct SheetCache {
    writer: Option<excel::Member>,
    bytes: usize,
    overflow: bool,
}
impl SheetCache {
    pub(super) fn finish(self, budget: &mut usize) -> Result<Option<Encoded>> {
        if let Some(writer) = self.writer {
            *budget -= self.bytes;
            Ok(Some(writer.finish()?))
        } else {
            Ok(None)
        }
    }
    pub(super) fn push(&mut self, data: &[u8], budget: usize, runtime: Runtime) -> Result<()> {
        if self.overflow || budget == 0 {
            return Ok(());
        }
        if data.len() > budget - self.bytes {
            self.writer = None;
            self.overflow = true;
            return Ok(());
        }
        if self.writer.is_none() {
            self.writer = Some(excel::Member::new(false, runtime)?);
        }
        self.writer.as_mut().unwrap().write_all(data)?;
        self.bytes += data.len();
        Ok(())
    }
}

fn edit(
    p: &Plan,
    name: &str,
    mut t: String,
    book: &Book,
    name_edits: &[Range<usize>],
) -> Result<String> {
    let has = |rule| p.has(rule, name);
    if has(rules::NAME_REF) {
        let mut edits: Vec<_> = name_edits.iter().map(|r| (r, None)).collect();
        for range in &book.invalid_refs {
            let at = name_edits.partition_point(|r| r.end <= range.start);
            if name_edits.get(at).is_none_or(|r| r.start >= range.end) {
                edits.push((range, Some("#REF!")));
            }
        }
        edits.sort_unstable_by_key(|(r, _)| r.start);
        let mut bytes = Vec::with_capacity(t.len());
        blocks::rewrite_with(
            &mut t.as_bytes(),
            t.len() as u64,
            &mut bytes,
            name,
            edits.into_iter(),
            &|_| {},
        )?;
        t = String::from_utf8(bytes)?;
        if t.contains("externalReferences") {
            // Only move adjacent workbook children, never fragments in comments.
            let doc = roxmltree::Document::parse(&t)?;
            let root = doc.root_element();
            if let Some(group) = root.children().find(|n| n.has_tag_name("definedNames"))
                && let Some(ext) = group
                    .next_sibling_element()
                    .filter(|n| n.has_tag_name("externalReferences"))
                && group.tag_name().namespace() == root.tag_name().namespace()
                && ext.tag_name().namespace() == root.tag_name().namespace()
            {
                let (a, b) = (group.range(), ext.range());
                let replacement =
                    format!("{}{}{}", &t[b.clone()], &t[a.end..b.start], &t[a.clone()]);
                t.replace_range(a.start..b.end, &replacement);
            }
        }
    } else if name == WB && !name_edits.is_empty() {
        t = names::without_ranges(t, name_edits)?;
    }
    if has(rules::QUERY_RANGE) {
        relationships::insert_bindings(&mut t, &book.bindings)?;
    }
    if name == "[Content_Types].xml"
        && p.has(rules::CONTROL, ONE)
        && !t.contains("Extension=\"vml\"")
    {
        t = t.replace(
            "</Types>",
            r#"<Default Extension="vml" ContentType="application/vnd.openxmlformats-officedocument.vmlDrawing"/></Types>"#,
        )
    }
    Ok(t)
}

fn modified(p: &Plan, name: &str) -> bool {
    p.actions.iter().any(|a| a.object == name)
        || (name == "[Content_Types].xml" && p.has(rules::CONTROL, ONE))
}

impl Book {
    fn write_modified(
        &mut self,
        f: &mut ZipFile<'_, impl Read>,
        o: &mut impl Write,
        p: &Plan,
        name_edits: &[Range<usize>],
        s: &Sink,
    ) -> Result<()> {
        let name = f.name().to_owned();
        if p.has(rules::BLANK_STYLES, &name) {
            web_step!(BlankWrite);
            let patch = self
                .blanks
                .remove(&name)
                .context("missing blank style patch")?;
            let size = f.size();
            patch.write(f, size, o, &name, s)?;
        } else if p.has(rules::COMPACT_LINKS, &name) || p.has(rules::LINK_TITLE, &name) {
            web_step!(LinkWrite);
            let patch = self.links.remove(&name).context("missing link patch")?;
            let compact = if p.has(rules::COMPACT_LINKS, &name) {
                patch.compact.context("missing compaction patch")?
            } else {
                links::Compact::Edits(Vec::new())
            };
            match compact {
                links::Compact::Bytes(bytes) => {
                    anyhow::ensure!(
                        !p.has(rules::LINK_TITLE, &name),
                        "missing link edit offsets"
                    );
                    o.write_all(&bytes)?;
                }
                links::Compact::Edits(mut edits) => {
                    if p.has(rules::LINK_TITLE, &name) {
                        let range = patch.title.context("missing title patch")?;
                        let i = edits.partition_point(|(r, _)| r.start < range.start);
                        edits.insert(i, (range, None));
                    }
                    let size = f.size();
                    blocks::rewrite(f, size, o, &name, edits.iter().map(|(r, n)| (r, *n)), s)?;
                }
            }
        } else {
            #[cfg(any(target_arch = "wasm32", feature = "client-diagnostics"))]
            if name == WB {
                web_step!(WorkbookWrite);
            } else if p.has(rules::NORMAL, &name) {
                web_step!(StylesWrite);
            } else {
                web_step!(Rewrite);
            }
            let size = f.size();
            if name == WB
                && size > blocks::LIMIT
                && !name_edits.is_empty()
                && !p.has(rules::NAME_REF, WB)
                && !p.has(rules::QUERY_RANGE, WB)
            {
                blocks::rewrite(f, size, o, &name, name_edits.iter().map(|r| (r, None)), s)?;
            } else if name == WB || name == "[Content_Types].xml" {
                let mut t = String::new();
                f.read_to_string(&mut t)?;
                let text = edit(p, &name, t, self, name_edits)?;
                o.write_all(text.as_bytes())?;
            } else if p.has(rules::NORMAL, &name) {
                blocks::rewrite_with(
                    f,
                    size,
                    o,
                    &name,
                    self.styles.iter().map(|(r, v)| (r, Some(v.as_str()))),
                    s,
                )?;
            } else {
                let mut edits = Vec::new();
                if let Some(patch) = self.sheets.get(&name) {
                    if p.has(rules::FORMULA, &name) {
                        edits.extend(patch.formulas.iter().map(|r| (r, None)));
                    }
                    if p.has(rules::COPIES, &name) {
                        edits.extend(patch.copies.iter().map(|r| (r, Some(1))));
                    }
                }
                if p.has(rules::CONTROL, &name) {
                    edits.push((
                        self.control
                            .as_ref()
                            .context("missing control declaration")?,
                        None,
                    ));
                }
                edits.sort_unstable_by_key(|(r, _)| r.start);
                blocks::rewrite(f, size, o, &name, edits.into_iter(), s)?;
            }
        }
        Ok(())
    }

    pub(crate) fn write(
        mut self,
        input: &mut File,
        out: &mut impl Write,
        p: &Plan,
        s: &Sink,
    ) -> Result<()> {
        let name_edits = std::mem::take(&mut self.names).selected(p);
        excel::write(&mut self, input, out, p, &name_edits, s)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cache_overflow_discards_partial_sheet() -> Result<()> {
        let runtime = Runtime {
            workers: 1,
            spool: |_| Box::new(std::io::Cursor::new(Vec::new())),
            compression: crate::platform::Compression::Excel,
        };
        let mut cache = SheetCache::default();
        cache.push(b"abc", 4, runtime)?;
        assert!(cache.writer.is_some());
        cache.push(b"12", 4, runtime)?;
        cache.push(b"3", 4, runtime)?;
        assert!(cache.writer.is_none());
        Ok(())
    }
}
