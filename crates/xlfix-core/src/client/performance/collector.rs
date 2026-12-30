//! Join evidence by relationship ID, never by ZIP order or a guessed sheet number.
use super::{Budget, LIMIT, Scan, Sheet, references, storage};
use crate::client::{guard::Observer, label};
use quick_xml::events::BytesStart;
use serde::Serialize;
use std::collections::{BTreeMap, HashMap};

/// Optional, ephemeral evidence. Does not belong to Diagnosis or a submitted plan.
#[derive(Debug, Default, Serialize)]
pub struct Profile {
    manual: bool,
    saved_calculation: bool,
    force_full: bool,
    frequent: BTreeMap<&'static str, (String, usize)>,
    directories: usize,
    links: usize,
    sheets: Vec<Sheet>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    storage: Vec<storage::Part>,
}

#[derive(Default)]
pub(crate) struct Collector {
    budget: Option<Budget>,
    sheet: Option<Scan>,
    collecting_rels: bool,
    rels: Vec<u8>,
    in_sheets: bool,
    invalid_order: bool,
    by_id: HashMap<String, usize>,
    titles: Vec<String>,
    profile: Profile,
    storage: storage::Archive,
}

impl Observer for Collector {
    fn start(&mut self, size: u64) {
        self.budget = Some(Budget::new(size));
    }

    fn part(&mut self, path: &str, size: u64, compressed: u64) {
        self.storage.start(path, size, compressed);
        self.sheet = Scan::new(path, size, self.profile.sheets.len());
        self.collecting_rels = path == "xl/_rels/workbook.xml.rels" && size <= LIMIT as u64;
    }

    fn chunk(&mut self, data: &[u8]) {
        if let (Some(sheet), Some(budget)) = (&mut self.sheet, &mut self.budget) {
            budget.observe(sheet, data);
        } else if self.collecting_rels {
            self.rels.extend_from_slice(data);
        } else {
            self.storage.chunk(data);
        }
    }

    fn finish_part(&mut self) {
        if let Some(sheet) = self.sheet.take() {
            self.profile.sheets.push(sheet.finish());
        }
        self.collecting_rels = false;
        self.storage.finish_part();
    }

    fn workbook(&mut self, depth: usize, tag: &BytesStart<'_>) {
        // Only retain short labels and IDs. Never keep formulas or cell values.
        let name = tag.local_name();
        if depth == 1 {
            self.in_sheets = name.as_ref() == b"sheets";
            if name.as_ref() == b"calcPr" {
                self.profile.calculation(tag);
            }
        } else if depth == 2 && self.in_sheets && name.as_ref() == b"sheet" && !self.invalid_order {
            self.invalid_order = self.add_sheet(tag).is_none();
        }
    }
}

fn attribute(tag: &BytesStart<'_>, key: &[u8]) -> Option<String> {
    let attr = tag
        .attributes()
        .flatten()
        .find(|a| a.key.local_name().as_ref() == key)?;
    if attr.value.len() > 1024 {
        return None;
    }
    let s = label(attr.unescape_value().ok()?.into_owned())?;
    (s.len() <= 192).then_some(s)
}

impl Profile {
    fn calculation(&mut self, tag: &BytesStart<'_>) {
        // A saved calculation is a hint only. A different version of Excel
        // can still invalidate it. No calculation chain is read or built.
        let mut saved = false;
        let mut completed = true;
        for attr in tag.attributes() {
            let Ok(a) = attr else {
                completed = false;
                break;
            };
            let value = a.value.as_ref();
            match a.key.as_ref() {
                b"calcMode" => self.manual = value == b"manual",
                b"forceFullCalc" => {
                    self.force_full = matches!(value, b"true" | b"1");
                    completed &= matches!(value, b"false" | b"0");
                }
                b"fullCalcOnLoad" => completed &= matches!(value, b"false" | b"0"),
                b"calcCompleted" => completed &= matches!(value, b"true" | b"1"),
                b"calcId" => {
                    saved = std::str::from_utf8(value)
                        .ok()
                        .and_then(|s| s.parse::<u32>().ok())
                        .is_some_and(|id| id > 0)
                }
                _ => {}
            }
        }
        self.saved_calculation = saved && completed;
    }
}

impl Collector {
    fn add_sheet(&mut self, tag: &BytesStart<'_>) -> Option<()> {
        if self.titles.len() >= 4096 {
            return None;
        }
        let id = attribute(tag, b"id")?;
        let name = attribute(tag, b"name")?;
        self.titles.push(name);
        self.by_id
            .insert(id, self.titles.len())
            .is_none()
            .then_some(())
    }

    fn paths(&mut self) -> Option<HashMap<String, usize>> {
        if self.invalid_order || self.titles.is_empty() {
            return None;
        }
        let doc = roxmltree::Document::parse_with_options(
            std::str::from_utf8(&self.rels).ok()?,
            roxmltree::ParsingOptions {
                nodes_limit: 32768,
                ..Default::default()
            },
        )
        .ok()?;
        crate::xml::worksheet_paths(&doc, std::mem::take(&mut self.by_id))
    }

    pub(crate) fn finish(mut self, (links, directories): (usize, usize)) -> Profile {
        self.profile.links = links;
        self.profile.directories = directories;
        let paths = self.paths().unwrap_or_default();
        self.profile.storage = self.storage.finish(&paths);
        let mut names = HashMap::new();
        if !paths.is_empty() {
            for (i, title) in self.titles.iter().enumerate() {
                names
                    .entry(title.to_uppercase())
                    .and_modify(|n| *n = 0)
                    .or_insert(i + 1);
            }
        }
        let sheets = &mut self.profile.sheets;
        for sheet in sheets.iter_mut() {
            if let Some(&index) = paths.get(&sheet.path) {
                sheet.index = index;
                sheet.title = self.titles[index - 1].clone();
            }
            sheet.refs.resolve(sheet.index, &names);
        }
        sheets.sort_by(|a, b| a.index.cmp(&b.index).then(a.path.cmp(&b.path)));
        self.profile.frequent = references::frequent(sheets);
        self.profile
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    const RELS: &str = r#"<Relationships>
        <Relationship Id="a" Target="worksheets/different.xml" Type="p/worksheet"/>
        <Relationship Id="b" Target="/xl/worksheets/second.xml" Type="p/worksheet"/>
    </Relationships>"#;
    const SHEET: &[u8] = br#"<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><sheetData><row r="1"><c r="B1"><f>SUM(Data!A1:A20000)</f><v>0</v></c></row></sheetData></worksheet>"#;

    fn part(c: &mut Collector, path: &str, data: &[u8]) {
        c.part(path, data.len() as u64, data.len() as u64);
        for bytes in data.chunks(31) {
            c.chunk(bytes);
        }
        c.finish_part();
    }

    fn inspect(rels: &str, id: &str) -> Profile {
        let mut c = Collector::default();
        c.start(1 << 20);
        part(&mut c, "xl/worksheets/second.xml", SHEET);
        part(&mut c, "xl/_rels/workbook.xml.rels", rels.as_bytes());
        part(&mut c, "xl/worksheets/different.xml", SHEET);
        c.workbook(1, &BytesStart::new("sheets"));
        c.workbook(
            2,
            &BytesStart::from_content(r#"sheet name="Data" r:id="a""#, 5),
        );
        let sheet = format!(r#"sheet name="A &amp; B" r:id="{id}""#);
        c.workbook(2, &BytesStart::from_content(sheet, 5));
        c.workbook(
            1,
            &BytesStart::from_content(r#"calcPr calcMode="manual" calcId="1""#, 6),
        );
        c.finish((7, 40))
    }

    #[test]
    fn zip_order_and_identifiers_are_independent() {
        let p = inspect(RELS, "b");
        assert_eq!((p.links, p.directories), (7, 40));
        assert!(p.manual && p.saved_calculation && !p.force_full);
        assert_eq!(p.sheets.len(), 2);
        let first = &p.sheets[0];
        let second = &p.sheets[1];
        assert_eq!(
            (first.index, first.title.as_str(), first.refs.other),
            (1, "Data", 0)
        );
        assert_eq!(
            (second.index, second.title.as_str(), second.refs.other),
            (2, "A & B", 1)
        );
        assert_eq!(
            (second.coverage, second.formulas, second.large_areas),
            ("full", 1, 1)
        );
    }

    #[test]
    fn ambiguous_or_external_metadata_must_not_invent_sheet_bindings() {
        for p in [
            inspect(RELS, "a"),
            inspect(&RELS.replace("second.xml", "different.xml"), "b"),
            inspect(&RELS.replace("Id=\"b\"", "Id=\"a\""), "b"),
            inspect("<broken/>", "b"),
            inspect(
                &RELS.replace(" Target=", " TargetMode=\"External\" Target="),
                "b",
            ),
        ] {
            assert_eq!(p.sheets.len(), 2);
            assert!(
                p.sheets
                    .iter()
                    .all(|s| s.index == 0 && s.title.is_empty() && s.refs.other == 0)
            );
        }
    }

    #[test]
    fn incomplete_calculations_and_limited_scans_stay_qualified() {
        for flag in [
            "forceFullCalc='1'",
            "fullCalcOnLoad='true'",
            "calcCompleted='0'",
            "calcCompleted='?'",
        ] {
            let mut c = Collector::default();
            c.workbook(
                1,
                &BytesStart::from_content(format!("calcPr calcId='10' {flag}"), 6),
            );
            assert_eq!(c.profile.force_full, flag.starts_with("force"));
            assert!(!c.profile.saved_calculation);
        }
        let mut c = Collector::default();
        c.start(1024);
        c.budget.as_mut().unwrap().spent = Duration::from_secs(2);
        c.part("xl/_rels/workbook.xml.rels", LIMIT as u64 + 1, 8192);
        c.chunk(RELS.as_bytes());
        c.finish_part();
        assert!(c.rels.is_empty());
        part(&mut c, "xl/worksheets/large.xml", SHEET);
        assert_eq!(c.finish((0, 0)).sheets[0].coverage, "budget");
    }
}
