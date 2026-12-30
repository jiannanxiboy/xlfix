// These adapters are appended to the production worksheet scanner only in
// isolated lab copies. The prototype exposes its evidence inside Diagnosis,
// and can sample the CLI repair probe, neither of which the real client does.
use super::{Archive, Names, relationships, targets};
use std::collections::HashMap;

#[derive(Debug, Default, Serialize)]
pub(crate) struct Report {
    pub manual: bool,
    pub saved_calculation: bool,
    pub force_full: bool,
    pub frequent: BTreeMap<&'static str, (String, usize)>,
    pub directories: usize,
    pub links: usize,
    #[serde(skip)]
    indexes: HashMap<String, usize>,
    #[serde(skip)]
    names: HashMap<String, usize>,
    #[serde(skip)]
    titles: Vec<String>,
    pub sheets: Vec<Sheet>,
}
impl Report {
    pub(super) fn index(&mut self, z: &mut Archive<'_>, names: &Names) {
        self.manual = names.manual;
        // Only saved workbook properties. Do not inspect or build the chain.
        // A different Excel version may still invalidate saved calculations.
        self.saved_calculation = names.saved_calculation;
        self.force_full = names.force_full;
        let file = "xl/_rels/workbook.xml.rels";
        if names.sheets.len() > 4096 || !z.by_name(file).is_ok_and(|f| f.size() <= LIMIT as u64) {
            return;
        }
        self.titles = names.labels.clone();
        for (i, (name, _)) in names.sheets.iter().enumerate() {
            if name.len() <= 192 {
                self.names
                    .entry(name.clone())
                    .and_modify(|v| *v = 0)
                    .or_insert(i + 1);
            }
        }
        let Ok(rels) = targets(z, file, "worksheet") else {
            return;
        };
        let order: HashMap<_, _> = names
            .sheets
            .iter()
            .enumerate()
            .map(|(i, (_, id))| (id.as_str(), i + 1))
            .collect();
        if order.len() != names.sheets.len() {
            return;
        }
        let mut seen = std::collections::HashSet::new();
        for (id, t) in rels {
            if let Some(&n) = order.get(id.as_str())
                && let Some(path) = relationships::resolve("xl", &t)
                && (!seen.insert(n) || self.indexes.insert(path, n).is_some())
            {
                self.indexes.clear();
                return;
            }
        }
    }
    pub(crate) fn merge(&mut self, mut v: Vec<Sheet>) {
        for s in &mut v {
            s.index = *self.indexes.get(&s.path).unwrap_or(&0);
            s.title = self
                .titles
                .get(s.index.wrapping_sub(1))
                .cloned()
                .unwrap_or_default();
            s.refs.resolve(s.index, &self.names);
        }
        v.sort_by(|a, b| a.index.cmp(&b.index).then(a.path.cmp(&b.path)));
        self.frequent = references::frequent(&mut v);
        self.sheets = v;
        self.titles.clear();
        self.names.clear();
        self.indexes.clear();
    }
}

pub(crate) struct Probe {
    scan: Scan,
    compact: bool,
    sampled: bool,
}

impl Probe {
    pub(crate) fn new(path: &str, size: u64, ordinal: usize) -> Option<Self> {
        let compact = size > LIMIT as u64 && std::env::var_os("BG_FULL_REPAIR").is_none();
        Some(Self {
            scan: Scan::new(path, size, ordinal)?,
            compact,
            sampled: compact && std::env::var_os("BG_WINDOW_REPAIR").is_some(),
        })
    }

    pub(crate) fn push(&mut self, bytes: &[u8]) {
        let sc = &mut self.scan;
        if self.sampled {
            let width = LIMIT / 8;
            sc.gapped = true;
            sc.sample(bytes, width);
            return;
        }
        if self.compact && sc.next == 0 && bytes.len() >= 8192 {
            let sample = &bytes[bytes.len() - 8192..];
            if sc.cell_end.find(sample).is_none() && memmem::find(sample, b"<c r=\"").is_some() {
                self.compact = false;
            }
        }
        if !self.compact {
            sc.push(bytes);
            return;
        }
        sc.next += bytes.len();
        if !sc.unsupported && !sc.closed && sc.compact(bytes).is_none() {
            sc.unsupported = true;
        }
    }

    pub(crate) fn finish(self) -> Sheet {
        let mut sheet = self.scan.finish();
        if self.compact && sheet.coverage == "full" {
            sheet.coverage = "formula";
        }
        sheet
    }
}

impl Scan {
    // A third CLI control uses eight non-overlapping 128 KiB windows. Only whole
    // rows count. Gaps are never filled and no sample is extrapolated.
    fn sample(&mut self, bytes: &[u8], width: usize) {
        let at = self.next;
        self.next += bytes.len();
        if self.unsupported || self.closed {
            return;
        }
        for i in 0..8 {
            let start = (self.out.bytes - width) / 7 * i;
            let end = start + width;
            if end <= at || start >= self.next {
                continue;
            }
            self.tail
                .extend_from_slice(&bytes[start.saturating_sub(at)..end.min(self.next) - at]);
            if end > self.next {
                continue;
            }
            let data = std::mem::take(&mut self.tail);
            let first = if i == 0 {
                0
            } else {
                memmem::find(&data, b"<row ").unwrap_or(data.len())
            };
            self.repeat.data.clear();
            if self.block(&data[first..]).is_none() || !self.header {
                self.unsupported = true;
                return;
            }
            self.tail.clear();
        }
    }

    // Optional CLI arm: omit data-cell accounting for large, dense sheets.
    // Only conventional adjacent unprefixed <c r=...><f...> records are candidates.
    // No formula tag, address, string or count is used to authorize a repair.
    fn candidates(&mut self, s: &[u8]) -> Option<()> {
        if self.cache.is_empty() {
            self.lookup_cols.resize(16385, 0);
            self.cache.resize_with(129, Default::default);
        }
        for i in memchr::memchr_iter(b'f', s) {
            if i == 0 || s[i - 1] != b'<' || !matches!(s.get(i + 1), Some(b'>' | b' ' | b'/')) {
                continue;
            }
            let before = &s[..i - 1];
            let cell = &before[memchr::memrchr(b'<', before)?..];
            let a = cell.strip_prefix(b"<c r=\"")?;
            let mut col = 0;
            let mut row = 0;
            for b in a.iter().take(12) {
                match b {
                    b'A'..=b'Z' if row == 0 && col < 703 => col = col * 26 + (b - b'@') as usize,
                    b'0'..=b'9' if row < 1048576 => row = row * 10 + (b - b'0') as usize,
                    b'"' => break,
                    _ => return None,
                }
            }
            if row == 0 || col == 0 || col > 16384 || row > 1048576 {
                return None;
            }
            let f = &s[i + 1..];
            let stop = memchr(b'>', f)?;
            self.out.formulas += 1;
            if stop > 0 {
                if f[stop - 1] == b'/' {
                    if memmem::find(&f[..stop], b"t=\"shared\"").is_some() {
                        self.out.shared_children += 1;
                    }
                    continue;
                }
                if memmem::find(&f[..stop], b"t=\"array\"").is_some() {
                    self.out.arrays += 1;
                }
            }
            let value = &f[stop + 1..];
            let len = memchr(b'<', value)?;
            if !value[len..].starts_with(b"</f>") {
                return None;
            }
            if len > 0 {
                let vertical = self.out.body(
                    row,
                    col,
                    &value[..len],
                    &mut self.cache,
                    &mut self.lookup_cols,
                    &mut self.refs,
                );
                if vertical && cell.ends_with(b" t=\"e\">") {
                    self.out.v_errors += 1;
                    self.out.v_na += value[len + 4..].starts_with(b"<v>#N/A</v>") as usize;
                }
            }
        }
        Some(())
    }

    fn compact(&mut self, data: &[u8]) -> Option<()> {
        let mut buf = std::mem::take(&mut self.tail);
        if buf.len() + data.len() > 2 * LIMIT {
            return None;
        }
        self.out.examined += data.len();
        let mut s = data;
        if !self.header {
            buf.extend_from_slice(data);
            let Some(i) = memmem::find(&buf, b"<sheetData>") else {
                self.tail = buf;
                return Some(());
            };
            self.head(&buf[..i])?;
            self.header = true;
            buf.drain(..i + 11);
            s = &[];
        }
        // Only stitch the split row. Scan the rest in place.
        if !buf.is_empty() && !s.is_empty() {
            let n = memmem::find(s, b"</row>").map_or(s.len(), |k| k + 6);
            buf.extend_from_slice(&s[..n]);
            s = &s[n..];
        }
        for block in [buf.as_slice(), s] {
            if block.is_empty() {
                continue;
            }
            let end = memmem::rfind(block, b"</row>").map_or(0, |j| j + 6);
            let rows = &block[..end];
            // A prefix with no closed cells is worth checking for repeated
            // styled rows. Always validate the full rows before counting.
            if !rows.is_empty()
                && self.cell_end.find(&rows[..rows.len().min(4096)]).is_none()
                && self.tail.is_empty()
            {
                self.out.examined -= rows.len();
                self.block(rows)?;
                if !self.tail.is_empty() {
                    return None;
                }
            } else {
                self.repeat.data.clear();
                self.candidates(rows)?;
            }
            let suffix = &block[end..];
            if let Some(pos) = memmem::find(suffix, b"</sheetData>") {
                self.candidates(&suffix[..pos])?;
                self.closed = true;
                return Some(());
            }
            self.tail.extend_from_slice(suffix);
        }
        Some(())
    }
}

#[cfg(test)]
mod probe_tests {
    use super::*;
    const XML: &str = r#"<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><cols><col min="400" max="403" hidden="1"/></cols><sheetData><row r="1"><c r="C1"><f>VLOOKUP(B1,[3]T!B:C,2,0)</f><v>0</v></c></row><row r="2"><c r="A2" s="5"/><c r="B2" s="8"/></row><row r="3"><c r="A3" s="5"/><c r="B3" s="8"/></row><row r="4"><c r="A4" s="5"/><c r="B4" s="9"/></row><row r="6"><c r="C6"><f t="shared" si="1"/><v>1</v></c></row></sheetData></worksheet>"#;
    #[test]
    fn compact_splits_and_trailing_row() {
        let xml = XML.replace("</sheetData>", r#"<row r="8"/></sheetData>"#);
        for size in 1..=xml.len() {
            let mut s = Probe::new("xl/worksheets/reordered.xml", xml.len() as u64, 0).unwrap();
            s.compact = true;
            for sub in xml.as_bytes().chunks(size) {
                s.push(sub);
            }
            let d = s.finish();
            assert_eq!(
                (d.coverage, d.formulas, d.vertical, d.v_whole, d.v_exact),
                ("formula", 2, 1, 1, 1),
                "size {size}"
            );
        }
    }
}
