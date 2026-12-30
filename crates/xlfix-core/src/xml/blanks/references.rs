//! A deletion changes the format at a real address. Reject opaque dependencies
//! and protect locally referenced columns, including shared formula copies.
use super::*;
use quick_xml::{Reader, events::Event};
use std::sync::LazyLock;

pub(super) fn dynamic(text: &str) -> bool {
    static DYNAMIC: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i)\b(?:INDIRECT|OFFSET|EVALUATE|GET\.CELL|REGISTER|CALL)\s*\(").unwrap()
    });
    DYNAMIC.is_match(text)
}

fn veto(layout: &mut Layout) {
    for c in &mut layout.columns {
        c.referenced = true;
    }
}

fn local(layout: &mut Layout, expr: &str, shift: usize) -> Result<()> {
    static A1: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"([A-Z]{1,3})[1-9][0-9]*(?::([A-Z]{1,3})[1-9][0-9]*)?").unwrap()
    });
    // Quoted text (including URL constants and literal brackets in FIND)
    // is not a range. Dynamic calls have already been checked by Guards.
    static STRINGS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#""(?:[^"]|"")*""#).unwrap());
    let expr = STRINGS.replace_all(expr, "");
    ensure!(!expr.contains('"'), "unterminated formula literal");
    let expr = expr.replace(['$', ' ', '\t', '\n', '\r'], "");
    let mut colons = expr.matches(':').count();
    for caps in A1.captures_iter(&expr) {
        let index = |x: &str| x.bytes().fold(0usize, |a, b| 26 * a + (b - b'@') as usize);
        let x = index(&caps[1]);
        let y = if let Some(e) = caps.get(2) {
            colons -= 1;
            index(e.as_str())
        } else {
            x
        };
        // A shared formula's defining cell need not be the leftmost copy.
        let lo = x.min(y).saturating_sub(shift).max(1);
        let hi = (x.max(y) + shift).min(layout.last.0);
        if lo <= hi {
            layout.protection_work += hi - lo + 1;
            ensure!(layout.protection_work <= 4_000_000, "excessive references");
            for c in &mut layout.columns[lo..=hi] {
                c.referenced = true;
            }
        }
    }
    // Whole-column, whole-row and complex ranges need a full formula resolver.
    if colons > 0 || expr.contains(['[', '!']) {
        veto(layout);
    }
    Ok(())
}

type Candidate = (String, u64, Layout);
struct Guards<'a> {
    sheets: &'a mut [Candidate],
    titles: Vec<[String; 2]>,
}

impl Guards<'_> {
    fn check(&mut self, text: &str, scope: Option<usize>, shift: usize) -> Result<()> {
        // A qualified OFFSET based on another sheet cannot move between
        // sheets. Keep the block on the named sheet, not unrelated ones.
        if dynamic(text) {
            static OFFSET: LazyLock<Regex> = LazyLock::new(|| {
                Regex::new(
                r"(?i)^\s*OFFSET\(\s*(?:#REF!|(?:'([^']|'')+'|(?:\[\d+\])?[\w.]+)!\$?[A-Z]{1,3}\$?[0-9]+)\s*[:,;]").unwrap()
            });
            ensure!(
                OFFSET.is_match(text) && !dynamic(&text[text.find('(').unwrap() + 1..]),
                "dynamic reference"
            );
        }
        let upper = text.to_uppercase();
        if upper.contains('!') {
            // A qualified reference can be in a different sheet, a defined
            // name, a chart or a hyperlink. Do not guess its relative range.
            static THREE_D: LazyLock<Regex> = LazyLock::new(|| {
                Regex::new(r"[^!\s,+*()/]+:[^!\s,+*()/]+!|'(?:[^']|'')*:(?:[^']|'')*'!").unwrap()
            });
            ensure!(!THREE_D.is_match(&upper), "3-D reference");
            for (i, keys) in self.titles.iter().enumerate() {
                // A sum may name the same sheet more than once. Restrict
                // each qualified A1 operand separately.
                static OPERAND: LazyLock<Regex> = LazyLock::new(|| {
                    Regex::new(r"^\$?[A-Z]{1,3}\$?[1-9][0-9]*(?::\$?[A-Z]{1,3}\$?[1-9][0-9]*)?(?:$|[-+*/,)^&<>=;])").unwrap()
                });
                let layout = &mut self.sheets[i].2;
                for key in keys {
                    for (offset, _) in upper.match_indices(key) {
                        let address = &upper[offset + key.len()..];
                        if let Some(part) = OPERAND.find(address)
                            && !dynamic(text)
                        {
                            local(layout, part.as_str(), shift)?;
                        } else {
                            veto(layout);
                        }
                    }
                }
            }
        }
        if let Some(i) = scope {
            local(&mut self.sheets[i].2, &upper, shift)?;
        }
        Ok(())
    }

    fn scan(
        &mut self,
        src: impl Read,
        scope: Option<usize>,
        size: u64,
        name: &str,
        s: &Sink,
    ) -> Result<()> {
        web_step!(BlankRefs);
        let mut reader = Reader::from_reader(BufReader::with_capacity(128 << 10, src));
        let mut buf = Vec::new();
        let mut formula = None;
        let mut text = String::new();
        let mut progress = 0;
        let mut width = MAX_COL;
        loop {
            buf.clear();
            let ev = reader.read_event_into(&mut buf)?;
            let empty = matches!(ev, Event::Empty(_));
            match ev {
                Event::Eof => break,
                Event::DocType(_) => bail!("unsupported DTD"),
                Event::Start(e) | Event::Empty(e) => {
                    let tag = e.local_name();
                    match tag.as_ref() {
                        b"conditionalFormatting" | b"dataValidation" => {
                            width = MAX_COL;
                            if let Some(sq) = e.try_get_attribute("sqref")? {
                                let (mut first, mut last) = (MAX_COL, 0);
                                for r in sq.unescape_value()?.split_ascii_whitespace() {
                                    let ((a, _), (b, _)) = bounds(r)?;
                                    first = first.min(a);
                                    last = last.max(b);
                                }
                                ensure!(last >= first, "missing range");
                                width = last - first;
                            }
                        }
                        b"f"
                        | b"formula"
                        | b"formula1"
                        | b"formula2"
                        | b"calculatedColumnFormula"
                        | b"totalsRowFormula" => {
                            // Relative references in validation and conditional
                            // formatting may be evaluated anywhere in sqref.
                            let mut shift =
                                if matches!(tag.as_ref(), b"formula" | b"formula1" | b"formula2") {
                                    width
                                } else {
                                    0
                                };
                            if let Some(a) = e.try_get_attribute("ref")? {
                                let ((lo, _), (hi, _)) = bounds(&a.unescape_value()?)?;
                                shift = hi - lo;
                            }
                            if !empty {
                                ensure!(formula.is_none(), "nested formula");
                                formula = Some(shift);
                                text.clear();
                            }
                        }
                        b"hyperlink" | b"cfvo" => {
                            for a in e.attributes() {
                                let a = a?;
                                if matches!(a.key.local_name().as_ref(), b"location" | b"val") {
                                    self.check(
                                        &a.unescape_value()?,
                                        scope,
                                        if tag.as_ref() == b"cfvo" { MAX_COL } else { 0 },
                                    )?;
                                }
                            }
                        }
                        _ => {}
                    }
                }
                Event::Text(t) if formula.is_some() => text.push_str(&t.unescape()?),
                Event::CData(t) if formula.is_some() => text.push_str(from_utf8(&t)?),
                Event::End(_) if formula.is_some() => {
                    self.check(&text, scope, formula.take().unwrap())?
                }
                _ => {}
            }
            let pos = reader.buffer_position();
            if pos - progress >= BLOCK as u64 && pos < size {
                emit(s, "blank-refs", name, pos, size, "bytes");
                progress = pos;
            }
        }
        ensure!(formula.is_none(), "incomplete formula");
        emit(s, "blank-refs", name, size, size, "bytes");
        Ok(())
    }
}

pub(super) fn protect(
    z: &mut Archive<'_>,
    workbook: &str,
    sheets: &mut [Candidate],
    s: &Sink,
    views: &Sheets,
) -> Result<()> {
    let doc = Document::parse(workbook)?;
    let rels = targets(z, "xl/_rels/workbook.xml.rels", "worksheet")?;
    let mut titles = Vec::new();
    for (name, ..) in sheets.iter() {
        let mut matches = rels.iter().filter(|(_, path)| {
            path.strip_prefix('/').unwrap_or(path) == name || format!("xl/{path}") == *name
        });
        let (id, _) = matches.next().context("unmapped sheet")?;
        ensure!(matches.next().is_none(), "ambiguous relationship");
        let sheet = doc
            .descendants()
            .find(|e| {
                e.has_tag_name((NS, "sheet")) && e.attribute((REL, "id")) == Some(id.as_str())
            })
            .context("missing sheet")?;
        let title = sheet
            .attribute("name")
            .context("untitled sheet")?
            .to_uppercase();
        titles.push([
            format!("{title}!"),
            format!("'{}'!", title.replace('\'', "''")),
        ]);
    }
    let mut guards = Guards { sheets, titles };
    for n in doc
        .descendants()
        .filter(|n| n.has_tag_name((NS, "definedName")))
    {
        let value = n.text().unwrap_or_default();
        if n.attribute("name") == Some("_xlnm._FilterDatabase")
            && let Some((title, range)) = value.rsplit_once('!')
        {
            let range = range.replace('$', "");
            let title = format!("{}!", title.to_uppercase());
            for (i, keys) in guards.titles.iter().enumerate() {
                if keys.contains(&title) {
                    let ((lo, top), (hi, bottom)) = bounds(&range)?;
                    let layout = &mut guards.sheets[i].2;
                    for x in lo..=hi.min(layout.last.0) {
                        if layout.columns[x].filter != Some((top, bottom)) {
                            layout.columns[x].referenced = true;
                        }
                    }
                }
            }
            continue;
        }
        guards.check(value, None, 0)?;
        if !value.contains('!')
            && !value.starts_with('"')
            && !value.starts_with('#')
            && value.parse::<f64>().is_err()
        {
            for (_, _, layout) in guards.sheets.iter_mut() {
                local(layout, &value.to_uppercase(), 0)?;
            }
        }
    }
    for i in 0..z.len() {
        let raw = z.by_index_raw(i)?;
        let name = raw.name().to_owned();
        let size = raw.size();
        drop(raw);
        ensure!(
            !name.ends_with("vbaProject.bin") && !name.starts_with("xl/ctrlProps/"),
            "opaque dependency"
        );
        if name.starts_with("xl/pivotCache/pivotCacheDefinition") && name.ends_with(".xml") {
            let mut reader = Reader::from_reader(BufReader::new(z.by_index(i)?));
            let mut buf = Vec::new();
            loop {
                buf.clear();
                match reader.read_event_into(&mut buf)? {
                    Event::Start(e) | Event::Empty(e)
                        if e.local_name().as_ref() == b"worksheetSource" =>
                    {
                        let title = e
                            .try_get_attribute("sheet")?
                            .context("unknown pivot sheet")?
                            .unescape_value()?
                            .to_uppercase()
                            + "!";
                        let range = e
                            .try_get_attribute("ref")?
                            .context("unknown pivot range")?
                            .unescape_value()?
                            .into_owned();
                        for (idx, keys) in guards.titles.iter().enumerate() {
                            if keys.contains(&title) {
                                guards.sheets[idx].2.protect(&range, false)?;
                            }
                        }
                        break;
                    }
                    Event::Eof => bail!("unknown pivot source"),
                    _ => {}
                }
            }
        }
        if !name.ends_with(".xml")
            || !["xl/worksheets/", "xl/charts/", "xl/tables/"]
                .iter()
                .any(|d| name.starts_with(d))
        {
            continue;
        }
        let scope = guards.sheets.iter().position(|(p, ..)| *p == name);
        if let Some(view) = views.get(&name) {
            guards.scan(view, scope, size, &name, s)?;
        } else {
            guards.scan(z.by_index(i)?, scope, size, &name, s)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::xml::blanks::tests::{layout_for, wide};

    fn eligible(formula: &str, scope: Option<usize>, shift: usize) -> Result<Vec<usize>> {
        let mut sheets = [(String::new(), 0, layout_for(&wide())?)];
        let mut guards = Guards {
            sheets: &mut sheets,
            titles: vec![["MY SHEET!".into(), "'MY SHEET'!".into()]],
        };
        guards.check(formula, scope, shift)?;
        Ok(sheets[0]
            .2
            .columns
            .iter()
            .enumerate()
            .filter_map(|(i, c)| (i >= 3 && !c.referenced).then_some(i))
            .collect())
    }

    #[test]
    fn direct_references_and_shared_copies_protect_columns() -> Result<()> {
        assert_eq!(eligible("F2", Some(0), 1)?, vec![3, 4, 8]);
        assert_eq!(eligible("SUM($C2:D$4)", Some(0), 2)?, vec![7, 8]);
        assert_eq!(eligible("'My Sheet'!$D$3", None, 0)?, vec![3, 5, 6, 7, 8]);
        assert_eq!(
            eligible("SUM('My Sheet'!D3)", None, 0)?,
            vec![3, 5, 6, 7, 8]
        );
        assert!(eligible("SUM(C:H)", Some(0), 0)?.is_empty());
        Ok(())
    }

    #[test]
    fn opaque_references_prevent_cleanup() {
        for formula in [
            "OFFSET(A1,0,2)",
            "indirect (\"C2\")",
            "SUM('first tab:last tab'!D3)",
        ] {
            assert!(eligible(formula, None, 0).is_err());
        }
    }
}
