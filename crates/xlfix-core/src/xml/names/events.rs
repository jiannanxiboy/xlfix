//! Track formula and attribute context across XML fragments.
use super::{Caller, Names, Sheet, attr, fragment};
use crate::xml::WB;
use anyhow::{Result, ensure};
use quick_xml::events::Event;

#[derive(Default)]
pub(in crate::xml) struct Part {
    reading: Option<(Vec<u8>, Sheet, bool)>,
    caller: Option<Caller>,
    value: String,
}

impl Part {
    pub(in crate::xml) fn scan(&mut self, names: &mut Names, path: &str, scope: Sheet, text: &str) {
        // Cache values, external sheet titles, relationship paths and XML
        // metadata are not references into this workbook.
        if names.ambiguous || path.starts_with("xl/externalLinks/") {
            return;
        }
        if let Some(u) = &mut names.unused {
            u.set_part(path);
        }
        if self.events(names, path, scope, text).is_err() {
            names.ambiguous = true;
        }
    }

    pub(in crate::xml) fn finish(self, names: &mut Names) {
        names.ambiguous |= self.reading.is_some();
    }

    fn events(&mut self, names: &mut Names, path: &str, scope: Sheet, text: &str) -> Result<()> {
        let mut r = fragment(text);
        loop {
            let event = r.read_event()?;
            match event {
                Event::Start(ref e) | Event::Empty(ref e) => {
                    let local = e.local_name();
                    let tag = local.as_ref();
                    let empty = matches!(event, Event::Empty(_));
                    let mut context = scope;
                    let weak = tag == b"t";
                    if matches!(tag, b"worksheetSource" | b"dataRef")
                        && let Some(title) = attr(e, b"sheet")?
                    {
                        context = names
                            .sheets
                            .iter()
                            .position(|(s, _)| *s == title.to_uppercase());
                    }
                    match tag {
                        b"definedName" if path == WB => {
                            context = attr(e, b"localSheetId")?.map(|s| s.parse()).transpose()?;
                            if let Some(u) = &mut names.unused {
                                u.begin(empty);
                            }
                            if !empty && let Some(key) = attr(e, b"name")? {
                                self.caller = names.groups.get(&key.to_uppercase()).and_then(|g| {
                                    let d = g
                                        .broken
                                        .iter()
                                        .find(|d| d.scope == context && d.compound.is_some())?;
                                    Some(Caller {
                                        start: d.range.start,
                                        single: g.single,
                                    })
                                });
                            }
                        }
                        b"f"
                        | b"formula"
                        | b"formula1"
                        | b"formula2"
                        | b"calculatedColumnFormula"
                        | b"totalsRowFormula"
                        | b"fmla"
                        | b"FmlaLink"
                        | b"FmlaRange"
                        | b"FmlaMacro"
                        | b"FmlaPict"
                        | b"FmlaGroup"
                        | b"t" => (),
                        b"c" | b"row" | b"v" | b"si" | b"sheetName" => continue,
                        _ => {
                            for a in e.attributes() {
                                let a = a?;
                                let key = a.key.local_name();
                                let key = key.as_ref();
                                if matches!(
                                    key,
                                    b"formula"
                                        | b"formula1"
                                        | b"formula2"
                                        | b"refersTo"
                                        | b"fmla"
                                        | b"fmlaLink"
                                        | b"fmlaRange"
                                        | b"linkedCell"
                                        | b"listFillRange"
                                        | b"macro"
                                ) || matches!(
                                    (tag, key),
                                    (b"worksheetSource" | b"queryTable" | b"dataRef", b"name")
                                        | (b"hyperlink", b"location")
                                        | (b"cfvo", b"val")
                                ) {
                                    let v = a.unescape_value()?;
                                    names.formula(v.strip_prefix('#').unwrap_or(&v), context, None);
                                } else if tag == b"Relationship" && key == b"Target" {
                                    let v = a.unescape_value()?;
                                    if let Some(name) = v.strip_prefix('#') {
                                        names.formula(name, None, None);
                                    }
                                }
                            }
                            continue;
                        }
                    }
                    if !empty {
                        ensure!(self.reading.is_none(), "nested reference");
                        self.reading = Some((tag.to_vec(), context, weak));
                        self.value.clear();
                    }
                }
                Event::Text(t) if self.reading.is_some() => self.value.push_str(&t.unescape()?),
                Event::CData(t) if self.reading.is_some() => {
                    self.value.push_str(std::str::from_utf8(&t)?)
                }
                Event::End(e)
                    if self
                        .reading
                        .as_ref()
                        .is_some_and(|(tag, _, _)| tag == e.local_name().as_ref()) =>
                {
                    let (_, context, weak) = self.reading.take().unwrap();
                    let caller = self.caller.take();
                    if weak {
                        names.weak(&self.value);
                    } else if self.value != "#REF!" {
                        names.formula(&self.value, context, caller);
                    }
                    if let Some(u) = &mut names.unused {
                        u.caller = None;
                    }
                }
                Event::Eof => return Ok(()),
                _ => (),
            }
        }
    }
}
