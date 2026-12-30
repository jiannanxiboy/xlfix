//! Read-only, bounded worksheet evidence from the existing client CRC stream.
//! This recognizes a subset of worksheet XML. Missing coverage must never
//! become a clean verdict or change any repair decision.
mod collector;
pub(super) use collector::Collector;
pub use collector::Profile;
mod dialect;
mod formula;
mod references;
mod storage;
use memchr::{memchr, memmem};
use serde::Serialize;
use std::collections::BTreeMap;

const LIMIT: usize = 1 << 20;
const MAX_SHEETS: usize = 128;
const MAX_COLS: usize = 256;
// Bounded A1 areas only. Count each stored formula body at most once.
const LARGE_AREA: u64 = 10_000;

#[derive(Debug, Default, Clone, Copy, Serialize, PartialEq)]
struct Span {
    n: usize,
    first: usize,
    last: usize,
    runs: usize,
    start: usize,
    end: usize,
    #[serde(skip)]
    current: usize,
}
impl Span {
    fn add(&mut self, r: usize) {
        self.extend(r, 1)
    }
    fn extend(&mut self, r: usize, n: usize) {
        if self.n == 0 {
            self.first = r;
        }
        if self.n == 0 || self.last + 1 != r {
            self.runs += 1;
            self.current = r;
        }
        self.n += n;
        let r = r + n - 1;
        self.last = r;
        if self.start == 0 || r - self.current > self.end - self.start {
            self.start = self.current;
            self.end = r;
        }
    }
}
#[derive(Debug, Default, Serialize, PartialEq)]
struct Location {
    col: usize,
    #[serde(flatten)]
    cells: Span,
    calls: usize,
}
#[derive(Debug, Default, Serialize)]
struct Sheet {
    index: usize,
    path: String,
    title: String,
    refs: references::Summary,
    bytes: usize,
    examined: usize,
    coverage: &'static str,
    rows: usize,
    cells: usize,
    content: usize,
    styled_empty: usize,
    errors: usize,
    na: usize,
    v_errors: usize,
    v_na: usize,
    content_end: usize,
    content_right: usize,
    defined: usize,
    last_start: usize,
    hidden: usize,
    formatted: Span,
    band_left: usize,
    band_right: usize,
    band_dense: bool,
    formulas: usize,
    bodies: usize,
    formula_bytes: usize,
    large_areas: usize,
    shared_children: usize,
    arrays: usize,
    lookup: usize,
    cross: usize,
    vertical: usize,
    exact: usize,
    whole: usize,
    sources: BTreeMap<u32, usize>,
    aggregates: usize,
    calls: usize,
    col_calls: usize,
    external_calls: usize,
    volatile: usize,
    uncertain: usize,
    truncated: bool,
    v_exact: usize,
    v_whole: usize,
    matched: usize,
    sumifs: usize,
    locations: Vec<Location>,
    groups: Vec<Location>,
}

#[derive(Default)]
struct Batch {
    key: formula::Pattern,
    col: usize,
    start: usize,
    n: usize,
}

impl Sheet {
    fn body(
        &mut self,
        r: usize,
        c: usize,
        raw: &[u8],
        cache: &mut [Batch],
        by_col: &mut [usize],
        refs: &mut references::Recorder,
    ) -> bool {
        self.bodies += 1;
        self.formula_bytes += raw.len();
        let batch = &mut cache[c % cache.len()];
        let hit = batch.key.matches(raw);
        if batch.n > 0 && (!hit || batch.col != c || batch.start + batch.n != r) {
            self.record(batch, by_col, refs);
            batch.n = 0;
        }
        if batch.n == 0 {
            if !hit {
                batch.key.reset(raw, &mut refs.pool);
            }
            batch.col = c;
            batch.start = r;
        }
        batch.n += 1;
        let area = batch.key.known.refs.largest;
        if area.size != 0 {
            self.large_areas += usize::from(area.size >= LARGE_AREA);
            refs.area(area, r, c)
        }
        batch.key.known.vertical
    }
    fn record(&mut self, b: &Batch, by_col: &mut [usize], refs: &mut references::Recorder) {
        let (r, c, n, f) = (b.start, b.col, b.n, &b.key.known);
        refs.push(r, c, n, &f.refs);
        self.lookup += n * f.lookup as usize;
        self.v_exact += n * f.v_exact as usize;
        self.v_whole += n * f.v_whole as usize;
        self.matched += n * f.matched as usize;
        self.sumifs += n * f.sumifs as usize;
        self.uncertain += n * f.unresolved as usize;
        self.volatile += n * f.volatile as usize;
        if f.cross {
            self.cross += n;
            self.vertical += n * f.vertical as usize;
            self.whole += n * f.whole as usize;
            self.exact += n * f.exact as usize;
            if f.source > 0 {
                if self.sources.len() < 64 || self.sources.contains_key(&f.source) {
                    *self.sources.entry(f.source).or_default() += n;
                } else {
                    self.truncated = true;
                }
            }
            let slot = &mut by_col[c];
            if *slot == 0 && self.locations.len() < MAX_COLS {
                self.locations.push(Location {
                    col: c,
                    ..Default::default()
                });
                *slot = self.locations.len();
            }
            if *slot > 0 {
                self.locations[*slot - 1].cells.extend(r, n);
            } else {
                self.truncated = true;
            }
        }
        if f.aggregates != 0 {
            self.aggregates += n;
            self.calls += n * f.aggregates as usize;
            self.col_calls += n * f.col_aggregates as usize;
            self.external_calls += n * f.ext_aggregates as usize;
            let k = match self.groups.iter().position(|p| p.col == c) {
                Some(i) => i,
                None if self.groups.len() < MAX_COLS => {
                    self.groups.push(Location {
                        col: c,
                        ..Default::default()
                    });
                    self.groups.len() - 1
                }
                _ => {
                    self.truncated = true;
                    return;
                }
            };
            self.groups[k].cells.extend(r, n);
            self.groups[k].calls += n * f.aggregates as usize;
        }
    }
}

struct MovingRange {
    col: usize,
    start: [u32; 2],
    end: [u32; 2],
    already_large: bool,
}

#[derive(Default)]
struct Repeat {
    data: Vec<u8>,
    offsets: Vec<usize>,
    width: usize,
    formula_cols: Vec<usize>,
    formula_slots: Vec<usize>,
    variable_ranges: Vec<MovingRange>,
    fixed_large: usize,
    formula_bytes: usize,
    retry_after: usize,
    left: usize,
    right: usize,
}
impl Repeat {
    // All row digits, addresses and style attributes must agree. If the prediction
    // fails, the ordinary scanner checks the actual row from its first byte.
    fn matches(&mut self, bytes: &[u8]) -> bool {
        let end = self.data.len();
        if end == 0 || bytes.len() < end {
            return false;
        }
        let digits = &mut self.data[8..8 + self.width];
        let Some(k) = digits.iter().rposition(|d| *d != b'9') else {
            return false;
        };
        digits[k] += 1;
        digits[k + 1..].fill(b'0');
        let d = digits[k];
        for &offset in &self.offsets {
            self.data[offset + k] = d;
            if k + 1 < self.width {
                self.data[offset + k + 1..offset + self.width].fill(b'0');
            }
        }
        bytes[..end] == self.data
    }
}

// An otherwise dense row can end with thousands of empty styled cells. Match
// a complete, previously parsed suffix with only the row numbers substituted.
#[derive(Default)]
struct Edge {
    bytes: Vec<u8>,
    positions: Vec<usize>,
    first: usize,
    last: usize,
    width: usize,
}
impl Edge {
    // A long suffix of styled cells has already been parsed. Its length
    // predicts a narrow window for the row terminator. Skip no bytes unless
    // both the prefix and the full suffix with updated row digits agree.
    fn verified_end(&mut self, s: &[u8], open: usize) -> Option<usize> {
        let start = s.strip_prefix(b"<row r=\"")?;
        let digits = start.get(..self.width)?;
        if start.get(self.width) != Some(&b'"') || !digits.iter().all(u8::is_ascii_digit) {
            return None;
        }
        let first = open + 1;
        let offset = first + self.bytes.len();
        let window = s.get(offset..s.len().min(offset + 8192))?;
        let close = offset + memmem::find(window, b"</row>")?;
        // Include the boundary: an earlier, shorter row must remain visible.
        if memmem::find(&s[first..close - self.bytes.len() + 5], b"</row>").is_some() {
            return None;
        }
        self.same(&s[first..close], digits).then_some(close + 6)
    }

    fn same(&mut self, row: &[u8], digits: &[u8]) -> bool {
        if self.bytes.is_empty() || self.width != digits.len() || row.len() < self.bytes.len() {
            return false;
        }
        let at = self.positions[0];
        for (k, &digit) in digits.iter().enumerate() {
            if self.bytes[at + k] != digit {
                for &o in &self.positions {
                    self.bytes[o + k] = digit;
                }
            }
        }
        row.ends_with(&self.bytes)
    }
    fn capture(&mut self, raw: &[u8], digits: &[u8], first: usize, last: usize, offsets: &[usize]) {
        self.bytes.clear();
        self.positions.clear();
        if offsets.len() < 128 || first == 0 {
            return;
        }
        let start = offsets[0]
            - 6
            - if first <= 26 {
                1
            } else if first <= 702 {
                2
            } else {
                3
            };
        self.bytes.extend_from_slice(&raw[start..raw.len() - 6]);
        self.positions.extend(offsets.iter().map(|o| o - start));
        self.width = digits.len();
        self.first = first;
        self.last = last;
    }
}

// Guard time is only a proxy for the cost of a complete inspection. Start with a
// short contiguous prefix, then keep the observer's own time under a rolling
// allowance. Qualify every gap, never use sampled numbers as workbook totals.
struct Budget {
    start: std::time::Instant,
    spent: std::time::Duration,
    prefix: u64,
    bytes: u64,
    cells: usize,
    bodies: usize,
}
impl Budget {
    fn new(size: u64) -> Self {
        Self {
            start: std::time::Instant::now(),
            spent: std::time::Duration::ZERO,
            prefix: (size / 32).min(16 * 1024 * 1024),
            bytes: 0,
            cells: 0,
            bodies: 0,
        }
    }
    fn observe(&mut self, sc: &mut Scan, chunk: &[u8]) {
        use std::time::{Duration, Instant};
        if self.spent >= Duration::from_millis(1250) {
            sc.stop_for_budget();
            return;
        }
        let begin = Instant::now();
        let elapsed = begin.duration_since(self.start).saturating_sub(self.spent);
        let dense = self.bodies > self.cells / 2;
        // A dense file can be cheap for the unmodified path even if it has many
        // formulas. Extended name and repair scans aren't guaranteed to run.
        let limit = if dense {
            elapsed / 2 + Duration::from_millis(1)
        } else {
            elapsed * 2 + Duration::from_millis(6)
        };
        let skip = self.bytes >= self.prefix && self.spent > limit && sc.header;
        self.bytes += chunk.len() as u64;
        let (cells, bodies) = (sc.out.cells, sc.out.bodies - sc.folded);
        sc.select(chunk, skip);
        self.cells += sc.out.cells - cells;
        self.bodies += sc.out.bodies - sc.folded - bodies;
        self.spent += begin.elapsed();
    }
}

// Match only standard scalar or shared-string payloads. A style index is
// optional. Formula, error and uncommon attribute layouts use normal parsing.
#[inline]
fn plain_value(mut tail: &[u8]) -> Option<&[u8]> {
    if let Some(rest) = tail.strip_prefix(b" s=\"") {
        let mut n = 0;
        while n < 6 && rest.get(n).is_some_and(u8::is_ascii_digit) {
            n += 1;
        }
        if n == 0 || rest.get(n) != Some(&b'"') {
            return None;
        }
        tail = &rest[n + 1..];
    }
    tail.strip_prefix(b"><v>")
        .or_else(|| tail.strip_prefix(b" t=\"s\"><v>"))
}

// The common shared follower has no formula text. Its identifier and
// cached scalar must terminate exactly. Unusual layouts stay on the
// general path; never expand a parent's expression over its followers.
#[inline]
fn shared_value(body: &[u8]) -> Option<(&[u8], bool)> {
    let rest = body.strip_prefix(b"<f t=\"shared\" si=\"")?;
    let mut n = 0;
    while n < 10 && rest.get(n).is_some_and(u8::is_ascii_digit) {
        n += 1;
    }
    if n == 0 {
        return None;
    }
    let value = rest[n..].strip_prefix(b"\"/><v>")?;
    let end = memchr(b'<', value)?;
    let tail = value[end..].strip_prefix(b"</v></c>")?;
    Some((tail, &value[..end] == b"#N/A"))
}

// One pass over a plain formula followed immediately by its cached value.
// Return the cell end and the formula length, retaining the original bytes.
#[inline]
fn simple_formula(body: &[u8]) -> Option<(usize, usize)> {
    let text = body.strip_prefix(b"<f>")?;
    let len = memchr(b'<', text)?;
    let value = text[len..].strip_prefix(b"</f><v>")?;
    let n = memchr(b'<', value)?;
    let remaining = value[n..].strip_prefix(b"</v></c>")?;
    Some((body.len() - remaining.len() - 4, len))
}

struct Scan {
    folded: usize,
    gapped: bool,
    resume: bool,
    edge: Edge,
    out: Sheet,
    next: usize,
    tail: Vec<u8>,
    header: bool,
    closed: bool,
    unsupported: bool,
    dialect: dialect::Dialect,
    row_end: memmem::Finder<'static>,
    cell_end: memmem::Finder<'static>,
    cache: Vec<Batch>,
    lookup_cols: Vec<usize>,
    refs: references::Recorder,
    repeat: Repeat,
    previous: usize,
    left: usize,
    right: usize,
    dense: bool,
}

impl Scan {
    fn new(path: &str, bytes: u64, ordinal: usize) -> Option<Self> {
        if !path.starts_with("xl/worksheets/")
            || !path.ends_with(".xml")
            || ordinal >= MAX_SHEETS
            || path.len() > 1024
            || bytes > usize::MAX as u64
        {
            return None;
        }
        let size = bytes as usize;
        Some(Self {
            folded: 0,
            gapped: false,
            resume: false,
            out: Sheet {
                path: path.to_owned(),
                bytes: size,
                ..Default::default()
            },
            next: 0,
            tail: vec![],
            header: false,
            closed: false,
            unsupported: false,
            dialect: Default::default(),
            row_end: memmem::Finder::new(b"</row>"),
            cell_end: memmem::Finder::new(b"</c>"),
            cache: Vec::new(),
            lookup_cols: Vec::new(),
            refs: Default::default(),
            repeat: Default::default(),
            edge: Edge::default(),
            previous: 0,
            left: 0,
            right: 0,
            dense: true,
        })
    }

    fn select(&mut self, bytes: &[u8], skip: bool) {
        if self.unsupported || self.closed || !self.header || (!skip && !self.resume) {
            return self.push(bytes);
        }
        self.gapped = true;
        self.tail.clear();
        self.repeat.data.clear();
        self.edge.bytes.clear();
        if skip {
            self.next += bytes.len();
            self.resume = true;
        } else if let Some(start) = memmem::find(bytes, self.dialect.row_open()) {
            self.next += start;
            self.resume = false;
            self.push(&bytes[start..]);
        } else {
            self.next += bytes.len();
        }
    }

    fn stop_for_budget(&mut self) {
        if !self.closed && !self.unsupported {
            self.out.coverage = "budget";
            self.unsupported = true;
        }
    }

    fn push(&mut self, bytes: &[u8]) {
        self.next += bytes.len();
        if self.unsupported || self.closed {
            return;
        }
        for data in bytes.chunks(128 << 10) {
            if self.block(data).is_none() {
                self.unsupported = true;
                break;
            }
        }
    }

    fn block(&mut self, data: &[u8]) -> Option<()> {
        if self.closed {
            return Some(());
        }
        self.out.examined += data.len();
        if self.tail.len() + data.len() > LIMIT + (128 << 10) {
            return None;
        }
        let mut buf = std::mem::take(&mut self.tail);
        buf.extend_from_slice(data);
        let mut s = buf.as_slice();
        if !self.header {
            if let Some(pos) = self.dialect.locate(s) {
                let Some(end) = memchr(b'>', &s[pos..]).map(|n| n + pos + 1) else {
                    self.tail = buf;
                    return Some(());
                };
                self.head(&s[..pos])?;
                self.header = true;
                if !self.dialect.prefix.is_empty() {
                    self.row_end =
                        memmem::Finder::new(format!("</{}row>", self.dialect.prefix).as_bytes())
                            .into_owned();
                }
                if s[pos..end].ends_with(b"/>") {
                    self.closed = true;
                    return Some(());
                }

                s = &s[end..];
            } else {
                self.tail = buf;
                return Some(());
            }
        }
        loop {
            if self.previous < 1_048_576 && self.repeat.matches(s) {
                self.previous += 1;
                self.out.rows += 1;
                if !self.repeat.formula_cols.is_empty() {
                    let n = self.repeat.formula_cols.len();
                    self.out.cells += n;
                    self.out.content += n;
                    self.out.formulas += n;
                    self.folded += n;
                    self.out.bodies += n;
                    self.out.formula_bytes += self.repeat.formula_bytes;
                    self.out.content_end = self.previous;
                    let k = self.cache.len();
                    self.out.large_areas += self.repeat.fixed_large;
                    let mut counted_col = 0;
                    for rect in &self.repeat.variable_ranges {
                        let (col, mut a, mut b) = (rect.col, rect.start, rect.end);
                        if a[1] == 0 {
                            a[1] = self.previous as u32
                        } else {
                            b[1] = self.previous as u32
                        }
                        let mut area = references::Area::default();
                        area.add(a, b);
                        // Rectangles of one cell are contiguous in the row template.
                        if area.size >= LARGE_AREA && !rect.already_large && counted_col != col {
                            self.out.large_areas += 1;
                            counted_col = col;
                        }
                        self.refs.area(area, self.previous, col);
                    }
                    for c in &self.repeat.formula_cols {
                        self.cache[c % k].n += 1;
                    }
                    s = &s[self.repeat.data.len()..];
                    continue;
                }
                self.out.cells += self.repeat.offsets.len();
                self.out.styled_empty += self.repeat.offsets.len();
                self.mark(
                    self.previous,
                    self.repeat.left,
                    self.repeat.right,
                    self.repeat.offsets.len(),
                );
                s = &s[self.repeat.data.len()..];
                continue;
            }
            if s.len() >= self.repeat.data.len() {
                if !self.repeat.data.is_empty() && !self.repeat.formula_cols.is_empty() {
                    self.repeat.retry_after = self.previous + 16;
                }
                self.repeat.data.clear();
            }
            s = s.trim_ascii_start();
            if s.len() < self.dialect.sheet_close().len() {
                break;
            }
            if s.starts_with(self.dialect.sheet_close()) {
                self.closed = true;
                break;
            }
            if !s.starts_with(self.dialect.row_open()) {
                return None;
            }
            let Some(open) = memchr(b'>', s) else { break };
            let mut verified = false;
            let end = if s[open - 1] == b'/' {
                open + 1
            } else {
                let width = self.row_end.needle().len();
                let edge = self.edge.bytes.len();
                let wide = edge >= 64 << 10
                    && open + 1 + edge + width <= LIMIT
                    && self.dialect.prefix.is_empty()
                    && !self.gapped
                    && s.starts_with(b"<row r=\"")
                    && s[open + 1..].starts_with(b"<c r=\"");
                if wide && s.len() < open + 1 + edge + width && self.out.examined < self.out.bytes {
                    // Wait for the rest, at most LIMIT. On a shorter final
                    // row the last block always takes the normal path.
                    break;
                }
                if let Some(last) = wide.then(|| self.edge.verified_end(s, open)).flatten() {
                    verified = true;
                    last
                } else {
                    // Only the row spanning blocks can reuse a previous search.
                    // Waiting for a wide suffix can also buffer *several* short
                    // rows, including terminators before this block's start.
                    let start = if edge >= 64 << 10 || s.len() != buf.len() {
                        open + 1
                    } else {
                        (open + 1).max(s.len().saturating_sub(data.len() + width - 1))
                    };
                    let Some(close) = self.row_end.find(&s[start..]) else {
                        break;
                    };
                    start + close + width
                }
            };
            let row = &s[..end];
            let children = &row[open + 1..];
            let fast = row.starts_with(b"<row r=\"")
                && (children.is_empty()
                    || children.starts_with(b"<c r=\"")
                    || children.starts_with(b"</row>"));
            if fast {
                self.row(row, open, verified)?
            } else {
                self.dialect.normalize(row)?;
                let norm = std::mem::take(&mut self.dialect.buf);
                self.row(&norm, memchr(b'>', &norm)?, false)?;
                self.dialect.buf = norm;
            }
            s = &s[end..];
        }
        let left = s.len();
        if left > LIMIT {
            return None;
        }
        let consumed = buf.len() - left;
        buf.copy_within(consumed.., 0);
        buf.truncate(left);
        self.tail = buf;
        Some(())
    }

    fn head(&mut self, s: &[u8]) -> Option<()> {
        let text = format!(
            "{}<sheetData/></{}worksheet>",
            std::str::from_utf8(s).ok()?,
            self.dialect.prefix
        );
        let doc = roxmltree::Document::parse_with_options(
            &text,
            roxmltree::ParsingOptions {
                nodes_limit: 32768,
                ..Default::default()
            },
        )
        .ok()?;
        let root = doc.root_element();
        if root.tag_name().name() != "worksheet"
            || !matches!(
                root.tag_name().namespace(),
                Some(
                    "http://schemas.openxmlformats.org/spreadsheetml/2006/main"
                        | "http://purl.oclc.org/ooxml/spreadsheetml/main"
                )
            )
        {
            return None;
        }
        for e in root
            .children()
            .filter(|x| x.has_tag_name("cols"))
            .flat_map(|e| e.children().filter(|x| x.has_tag_name("col")))
        {
            let min: usize = e.attribute("min")?.parse().ok()?;
            let max: usize = e.attribute("max")?.parse().ok()?;
            if min == 0 || max < min || max > 16_384 {
                return None;
            }
            self.out.defined += 1;
            self.out.last_start = self.out.last_start.max(min);
            if matches!(e.attribute("hidden"), Some("1" | "true")) {
                self.out.hidden += 1;
            }
        }
        Some(())
    }

    fn mark(&mut self, r: usize, l: usize, h: usize, n: usize) {
        if self.out.formatted.last + 1 != r || self.out.formatted.n == 0 {
            self.left = l;
            self.right = h;
            self.dense = true;
        }
        self.dense &= l == self.left && h == self.right && n == h - l + 1;
        self.left = self.left.min(l);
        self.right = self.right.max(h);
        self.out.formatted.add(r);
        if self.out.formatted.end == r {
            self.out.band_left = self.left;
            self.out.band_right = self.right;
            self.out.band_dense = self.dense;
        }
    }

    fn row(&mut self, whole: &[u8], open: usize, verified: bool) -> Option<()> {
        self.repeat.data.clear();
        self.repeat.offsets.clear();
        self.repeat.formula_cols.clear();
        self.repeat.formula_slots.clear();
        self.repeat.variable_ranges.clear();
        self.repeat.fixed_large = 0;
        self.repeat.formula_bytes = 0;
        let raw = whole.strip_prefix(b"<row r=\"")?;
        let nd = memchr(b'"', raw)?;
        let digits = &raw[..nd];
        if nd == 0 || nd > 7 || digits[0] == b'0' || !digits.iter().all(u8::is_ascii_digit) {
            return None;
        }
        let r = digits
            .iter()
            .fold(0usize, |n, d| n * 10 + (*d - b'0') as usize);
        if r <= self.previous || r > 1048576 {
            return None;
        }
        self.previous = r;
        self.out.rows += 1;
        if whole[open - 1] == b'/' {
            return Some(());
        }
        let mut row = &whole[open + 1..whole.len() - 6];
        let wide = whole.len() > 64 << 10;
        if !wide && !self.edge.bytes.is_empty() {
            // A short row ends the wide run. Do not buffer future short
            // rows up to the length of an unrelated earlier suffix.
            self.edge.bytes.clear();
        }
        let can_repeat = !wide && r > self.repeat.retry_after;
        let matched = verified || (wide && self.edge.same(row, digits));
        if matched {
            row = &row[..row.len() - self.edge.bytes.len()];
        }
        let mut edge_col = 0;
        let mut only_styles = true;
        let (mut left, mut right, mut n) = (0, 0, 0);
        while !row.is_empty() {
            if row[0] != b'<' {
                row = row.trim_ascii_start();
                if row.is_empty() {
                    break;
                }
            }
            let a = row.strip_prefix(b"<c r=\"")?;
            let (mut col, mut idx) = (0, 0);
            for &b in a.iter().take(3) {
                if !b.is_ascii_uppercase() {
                    break;
                }
                col = col * 26 + (b - b'@') as usize;
                idx += 1;
            }
            if col <= right
                || col > 16384
                || a.get(idx..idx + nd) != Some(digits)
                || a.get(idx + nd) != Some(&b'"')
            {
                return None;
            }
            if left == 0 {
                left = col
            }
            right = col;
            n += 1;
            let cell_digits = whole.len() - row.len() + idx;
            let tail = &a[idx + nd + 1..];
            if let Some(text) = plain_value(tail) {
                // Check both terminators before bypassing generic parsing.
                let size = memchr(b'<', text)?;
                if let Some(next) = text[size..].strip_prefix(b"</v></c>") {
                    self.out.cells += 1;
                    self.out.content += 1;
                    self.out.content_right = self.out.content_right.max(col);
                    self.out.content_end = r;
                    only_styles = false;
                    if wide {
                        self.repeat.offsets.clear()
                    }
                    row = next;
                    continue;
                }
            }
            let end = memchr(b'>', tail)?;
            let attrs = &tail[..end];
            self.out.cells += 1;
            if attrs.ends_with(b"/") {
                if attrs.starts_with(b" s=\"") || memmem::find(attrs, b" s=\"").is_some() {
                    self.out.styled_empty += 1;
                    if only_styles || (wide && !matched) {
                        if self.repeat.offsets.is_empty() {
                            edge_col = col;
                        }
                        self.repeat
                            .offsets
                            .push(whole.len() - 6 - row.len() + 6 + idx);
                    }
                } else {
                    only_styles = false;
                    if wide {
                        self.repeat.offsets.clear();
                    }
                }
                row = &tail[end + 1..];
                continue;
            }
            only_styles = false;
            if wide {
                self.repeat.offsets.clear();
            }
            let body = &tail[end + 1..];
            if let Some((next, na)) = shared_value(body) {
                let error = attrs.ends_with(b" t=\"e\"") || attrs.starts_with(b" t=\"e\" ");
                self.out.content += 1;
                self.out.content_right = self.out.content_right.max(col);
                self.out.content_end = r;
                self.out.errors += error as usize;
                self.out.na += (error && na) as usize;
                self.out.formulas += 1;
                self.out.shared_children += 1;
                row = next;
                continue;
            }
            let simple = simple_formula(body);
            let end = if let Some((end, _)) = simple {
                end
            } else if let Some(value) = body.strip_prefix(b"<v>") {
                let len = memchr(b'<', value)?;
                if value[len..].starts_with(b"</v></c>") {
                    len + 7
                } else {
                    self.cell_end.find(body)?
                }
            } else {
                self.cell_end.find(body)?
            };
            let inner = body[..end].trim_ascii();
            row = &body[end + 4..];
            if inner.is_empty() {
                continue;
            }
            if !inner.starts_with(b"<v>")
                && !inner.starts_with(b"<v/>")
                && !inner.starts_with(b"<is>")
                && !inner.starts_with(b"<f>")
                && !inner.starts_with(b"<f ")
                && !inner.starts_with(b"<f/>")
            {
                return None;
            }
            self.out.content += 1;
            self.out.content_right = self.out.content_right.max(col);
            self.out.content_end = r;
            let error = attrs.ends_with(b" t=\"e\"") || attrs.starts_with(b" t=\"e\" ");
            let na = error && inner.ends_with(b"<v>#N/A</v>");
            self.out.errors += error as usize;
            self.out.na += na as usize;
            if inner.starts_with(b"<f") {
                let f_end = if simple.is_some() {
                    2
                } else {
                    memchr(b'>', inner)?
                };
                let f_attr = &inner[..f_end];
                self.out.formulas += 1;
                if f_attr.ends_with(b"/") {
                    if memmem::find(f_attr, b"t=\"shared\"").is_some() {
                        self.out.shared_children += 1;
                    }
                    continue;
                }
                if f_end > 2 && memmem::find(f_attr, b"t=\"array\"").is_some() {
                    self.out.arrays += 1;
                }
                let expr = &inner[f_end + 1..];
                let len = if let Some((_, size)) = simple {
                    size
                } else {
                    let size = memchr(b'<', expr)?;
                    if !expr[size..].starts_with(b"</f>") {
                        return None;
                    }
                    size
                };
                if len == 0 {
                    continue;
                }
                if self.cache.is_empty() {
                    self.lookup_cols.resize(16385, 0);
                    self.cache.resize_with(129, Default::default);
                }
                let vertical = self.out.body(
                    r,
                    col,
                    &expr[..len],
                    &mut self.cache,
                    &mut self.lookup_cols,
                    &mut self.refs,
                );
                if can_repeat
                    && !error
                    && f_attr == b"<f"
                    && n <= self.cache.len()
                    && n == self.repeat.formula_cols.len() + 1
                {
                    self.repeat.formula_cols.push(col);
                    self.repeat.formula_bytes += len;
                    self.repeat.formula_slots.push(cell_digits);
                    let origin = expr.as_ptr() as usize - whole.as_ptr() as usize;
                    let ranges = &mut self.repeat.variable_ranges;
                    let begin = ranges.len();
                    let fixed_large = self.cache[col % self.cache.len()].key.positions(
                        &expr[..len],
                        digits,
                        origin,
                        &mut self.repeat.formula_slots,
                        |start, end| {
                            ranges.push(MovingRange {
                                col,
                                start,
                                end,
                                already_large: false,
                            })
                        },
                    );
                    if fixed_large {
                        self.repeat.fixed_large += 1;
                        for rect in &mut ranges[begin..] {
                            rect.already_large = true;
                        }
                    }
                }
                if vertical {
                    self.out.v_errors += error as usize;
                    self.out.v_na += na as usize;
                }
            }
        }
        if matched {
            if right >= self.edge.first {
                return None;
            }
            if left == 0 {
                left = self.edge.first;
            }
            right = self.edge.last;
            n += self.edge.positions.len();
            self.out.cells += self.edge.positions.len();
            self.out.styled_empty += self.edge.positions.len();
        } else if wide {
            self.edge
                .capture(whole, digits, edge_col, right, &self.repeat.offsets);
        }
        if n > 0
            && self.repeat.formula_cols.len() == n
            && self
                .repeat
                .formula_cols
                .iter()
                .all(|&c| self.cache[c % self.cache.len()].col == c)
        {
            std::mem::swap(&mut self.repeat.offsets, &mut self.repeat.formula_slots);
            self.repeat.data.extend_from_slice(whole);
            self.repeat.width = nd;
        } else if only_styles && n > 0 {
            self.mark(r, left, right, n);
            if whole.len() <= 64 << 10 {
                self.repeat.data.extend_from_slice(whole);
                self.repeat.width = nd;
                self.repeat.left = left;
                self.repeat.right = right;
            }
        }
        Some(())
    }
    fn finish(mut self) -> Sheet {
        for batch in &self.cache {
            if batch.n > 0 {
                self.out
                    .record(batch, &mut self.lookup_cols, &mut self.refs)
            }
        }
        self.out.refs = self.refs.finish();
        self.out.coverage = if self.out.coverage == "budget" {
            "budget"
        } else if self.unsupported || self.next < self.out.bytes || !self.header {
            "partial"
        } else if self.gapped {
            "sampled"
        } else if self.closed {
            "full"
        } else {
            "partial"
        };
        self.out
            .locations
            .sort_by_key(|p| (std::cmp::Reverse(p.cells.n), p.col));
        self.out
            .groups
            .sort_by_key(|p| (std::cmp::Reverse(p.calls), p.col));
        self.out.truncated |= self.out.locations.len() > 16 || self.out.groups.len() > 16;
        self.out.locations.truncate(16);
        self.out.groups.truncate(16);
        self.out
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    fn letters(mut col: usize) -> String {
        let mut value = String::new();
        while col != 0 {
            col -= 1;
            value.insert(0, char::from(b'A' + (col % 26) as u8));
            col /= 26;
        }
        value
    }

    const XML: &str = r#"<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><cols><col min="400" max="403" hidden="1"/></cols><sheetData><row r="1"><c r="C1"><f>VLOOKUP(B1,[3]T!B:C,2,0)</f><v>0</v></c></row><row r="2"><c r="A2" s="5"/><c r="B2" s="8"/></row><row r="3"><c r="A3" s="5"/><c r="B3" s="8"/></row><row r="4"><c r="A4" s="5"/><c r="B4" s="9"/></row><row r="6"><c r="C6"><f t="shared" si="1"/><v>1</v></c></row></sheetData></worksheet>"#;
    #[test]
    fn every_split() {
        for i in 0..=XML.len() {
            let mut s = Scan::new("xl/worksheets/a.xml", XML.len() as u64, 0).unwrap();
            s.push(&XML.as_bytes()[..i]);
            s.push(&XML.as_bytes()[i..]);
            let d = s.finish();
            assert_eq!(d.coverage, "full", "{i}");
            assert_eq!(
                (d.cross, d.formulas, d.shared_children, d.exact, d.whole),
                (1, 2, 1, 1, 1)
            );
            assert_eq!(
                (
                    d.last_start,
                    d.hidden,
                    d.rows,
                    d.cells,
                    d.styled_empty,
                    d.formatted.n
                ),
                (400, 1, 5, 8, 6, 3)
            );
            assert_eq!(
                (
                    d.formatted.start,
                    d.formatted.end,
                    d.band_left,
                    d.band_right,
                    d.band_dense
                ),
                (2, 4, 1, 2, true)
            );
        }
    }
    #[test]
    fn limits_never_become_a_negative() {
        let mut s = Scan::new("xl/worksheets/test.xml", XML.len() as u64, 0).unwrap();
        s.push(&XML.as_bytes()[..55]);
        s.stop_for_budget();
        s.push(&XML.as_bytes()[55..]);
        assert_eq!(s.finish().coverage, "budget");
        assert!(Scan::new("xl/worksheets/test.xml", 256, MAX_SHEETS).is_none());
    }
    #[test]
    fn predicted_suffix_never_hides_shorter_rows_or_eats_a_final_formula() {
        let mut xml = String::from(XML.split("<sheetData>").next().unwrap());
        xml.push_str("<sheetData>");
        for r in 12..=17 {
            xml.push_str(&format!(
                "<row r=\"{r}\"><c r=\"A{r}\" t=\"s\"><v>1</v></c>"
            ));
            if r == 12 || r == 16 {
                for c in 2..=4050 {
                    let addr = format!("{}{r}", letters(c));
                    xml.push_str(&format!("<c r=\"{addr}\" s=\"7\"/>"));
                }
            } else {
                xml.push_str(&format!(
                    "<c r=\"B{r}\" s=\"9\" t=\"e\"><f>A{r}</f><v>#N/A</v></c>"
                ));
            }
            xml.push_str("</row>");
        }
        xml.push_str("</sheetData></worksheet>");
        for size in [101, 4093, 65536, 150000] {
            let mut s = Scan::new("xl/worksheets/test.xml", xml.len() as u64, 0).unwrap();
            for chunk in xml.as_bytes().chunks(size) {
                s.push(chunk);
            }
            let d = s.finish();
            assert_eq!(
                (d.coverage, d.rows, d.cells, d.content),
                ("full", 6, 8108, 10)
            );
            assert_eq!(
                (d.styled_empty, d.formulas, d.errors, d.na),
                (8098, 4, 4, 4)
            );
        }
    }

    #[test]
    fn fast_shared_followers_count_cached_errors_without_fabricating_bodies() {
        let mut xml = String::from(XML.split("<sheetData>").next().unwrap());
        xml.push_str(r#"<sheetData><row r="1"><c r="A1" s="21" t="e"><f t="shared" si="12"/><v>#N/A</v></c><c r="B1" t="str"><f t="shared" si="1"/><v>#N/A</v></c><c r="C1" s="1"><f ca="1" t="shared" si="1"/><v>1</v></c><c r="D1" s="88" t="s"><v>3</v></c></row></sheetData></worksheet>"#);
        for size in [1, 17, 256, 65536] {
            let mut s = Scan::new("xl/worksheets/test.xml", xml.len() as u64, 0).unwrap();
            for chunk in xml.as_bytes().chunks(size) {
                s.push(chunk);
            }
            let d = s.finish();
            assert_eq!(
                (d.coverage, d.content, d.cells, d.content_right),
                ("full", 4, 4, 4)
            );
            assert_eq!(
                (d.formulas, d.shared_children, d.bodies, d.errors, d.na),
                (3, 3, 0, 1, 1)
            );
        }
    }

    #[test]
    fn wide_tail_revalidates_and_preserves_formula_locations() {
        let mut xml = String::from(XML.split("<sheetData>").next().unwrap());
        xml.push_str("<sheetData>");
        for r in 8..=12 {
            xml.push_str(&format!("<row r=\"{r}\"><c r=\"A{r}\"><v>3</v></c>"));
            for c in 2..=4000 {
                let addr = format!("{}{r}", letters(c));
                if r == 11 && c == 2400 {
                    xml.push_str(&format!("<c r=\"{addr}\"><f>SUMIF(A:A,B2)</f></c>"));
                } else {
                    xml.push_str(&format!("<c r=\"{addr}\" s=\"7\"/>"));
                }
            }
            xml.push_str("</row>");
        }
        xml.push_str("</sheetData></worksheet>");
        for size in [2017, 65536, 128 << 10] {
            let mut s = Scan::new("xl/worksheets/wide.xml", xml.len() as u64, 0).unwrap();
            for sub in xml.as_bytes().chunks(size) {
                s.push(sub)
            }
            let d = s.finish();
            assert_eq!(
                (
                    d.coverage,
                    d.rows,
                    d.cells,
                    d.styled_empty,
                    d.formulas,
                    d.calls
                ),
                ("full", 5, 20000, 19994, 1, 1)
            );
            assert_eq!((d.groups[0].col, d.groups[0].cells.first), (2400, 11));
        }
    }
    #[test]
    fn repeated_rows_validate_addresses_values_flags_and_breaks() {
        let mut xml = String::from(
            r#"<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><sheetData>"#,
        );
        let mut len = 0;
        for n in 1..115 {
            let a = if n == 32 {
                format!("VLOOKUP(B{n},T!A:C,2,0)")
            } else {
                format!("VLOOKUP(B{n},[2]T!A:C,2,0)")
            };
            let b = if n == 71 {
                "SUMIF(A:A,D1)".into()
            } else {
                format!("SUM(B{n},C{n})")
            };
            len += a.len() + b.len();
            let attrs = if n == 99 { " t=\"e\"" } else { "" };
            let v = if n == 99 { "#N/A" } else { "0" };
            xml.push_str(&format!(r#"<row r="{n}"><c r="A{n}"{attrs}><f>{a}</f><v>{v}</v></c><c r="D{n}"><f>{b}</f><v>1</v></c></row>"#));
        }
        xml.push_str("</sheetData></worksheet>");
        for size in [9, 111, 192, 65536] {
            let mut s = Scan::new("xl/worksheets/test.xml", xml.len() as u64, 0).unwrap();
            for piece in xml.as_bytes().chunks(size) {
                s.push(piece)
            }
            assert!(s.folded > 0);
            let s = s.finish();
            assert_eq!(s.coverage, "full");
            assert_eq!(
                (
                    s.formula_bytes,
                    s.bodies,
                    s.formulas,
                    s.vertical,
                    s.v_na,
                    s.calls,
                    s.rows
                ),
                (len, 228, 228, 113, 1, 1, 114)
            );
            assert_eq!(
                (
                    s.locations[0].cells.runs,
                    s.locations[0].cells.start,
                    s.locations[0].cells.end
                ),
                (2, 33, 114)
            );
        }
    }
    #[test]
    fn folded_ranges_change_size_and_break_on_exceptions() {
        let mut xml = String::from(XML.split("<sheetData>").next().unwrap());
        xml.push_str("<sheetData>");
        for r in 1..=240 {
            let last = if r == 68 { 999 } else { r };
            xml.push_str(&format!(r#"<row r="{r}"><c r="A{r}"><f>MAX(Data!$D$1:D{last})</f></c><c r="C{r}"><f>SUM(B{r}:D{r},D{r}:E$8)</f></c></row>"#));
        }
        xml.push_str("</sheetData></worksheet>");
        for size in [7, 128, 1234, 65536] {
            let mut s = Scan::new("xl/worksheets/r.xml", xml.len() as u64, 0).unwrap();
            for part in xml.as_bytes().chunks(size) {
                s.push(part)
            }
            assert!(s.folded > 0);
            let d = s.finish();
            assert_eq!((d.coverage, d.bodies, d.refs.tokens), ("full", 480, 720));
            let (a, c, r) = d.refs.largest.unwrap();
            assert_eq!((a.size, c, r), (999, 1, 68));
        }
    }

    #[test]
    fn count_large_finite_ranges_once_per_formula_across_repeated_rows() {
        let mut xml = String::from(XML.split("<sheetData>").next().unwrap());
        xml.push_str("<sheetData>");
        let mut expected = 0;
        for r in 9950..=10100 {
            let end = if r == 10061 { 17 } else { r };
            xml.push_str(&format!(r#"<row r="{r}">"#));
            for (c, text, hit) in [
                ("A", format!("MAX(Data!$A$1:A{end})"), end >= 10000),
                ("B", format!("X(A1:A20000,B1:B{r})"), true),
                ("C", format!("X(A1:A{r},B1:B{r})"), r >= 10000),
                ("D", format!("X(A{r}:XFD{r})"), true),
                ("E", "X(A1:A9999,A:A,2:2)".to_string(), false),
                ("F", "X(A1:A10000,A1:A10001)".to_string(), true),
                ("G", format!("X(A{r}:A20000)"), r <= 10001),
                ("H", format!("X(A1:A{r},B1:B2,C1:C2,D1:D2,E1:E20000)"), true),
            ] {
                xml.push_str(&format!(r#"<c r="{c}{r}"><f>{text}</f></c>"#));
                expected += usize::from(hit);
            }
            xml.push_str("</row>");
        }
        xml.push_str("</sheetData></worksheet>");
        for size in [11, 257, 8192, 131072] {
            let mut scan = Scan::new("xl/worksheets/a.xml", xml.len() as u64, 0).unwrap();
            for block in xml.as_bytes().chunks(size) {
                scan.push(block);
            }
            assert!(scan.folded > 0);
            let sheet = scan.finish();
            assert_eq!(sheet.coverage, "full");
            assert_eq!(sheet.large_areas, expected, "block size {size}");
            assert!(sheet.large_areas <= sheet.bodies);
        }
    }

    #[test]
    fn resumption_does_not_fabricate_adjacency() {
        let start = r#"<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><sheetData><row r="1"><c r="B1"><f>VLOOKUP(A1,[2]T!B:C,2,0)</f></c></row><row r="2"><c r="B2"><f>V"#;
        let gap = "LOOKUP(A2,[2]T!B:C,2,0)</f>";
        let end = r#"</c></row><row r="3"><c r="B3"><f>VLOOKUP(A3,[2]T!B:C,2,0)</f></c></row></sheetData></worksheet>"#;
        let mut s = Scan::new(
            "xl/worksheets/test.xml",
            (start.len() + gap.len() + end.len()) as u64,
            0,
        )
        .unwrap();
        s.select(start.as_bytes(), false);
        s.select(gap.as_bytes(), true);
        s.select(end.as_bytes(), false);
        let s = s.finish();
        assert_eq!(
            (
                s.coverage,
                s.formulas,
                s.vertical,
                s.locations[0].cells.runs
            ),
            ("sampled", 2, 2, 2)
        );
    }
    #[test]
    fn prefixed_and_reordered_xml() {
        let xml = r#"<x:worksheet xmlns:x='http://schemas.openxmlformats.org/spreadsheetml/2006/main'><x:sheetData><x:row spans='1:5' r='2'><x:c t='e' s='8' r='B2'><x:f>VLOOKUP(C2,[4]Other!A:G,2,0)</x:f><x:v>#N/A</x:v></x:c><x:c s='3' r='E2'/></x:row></x:sheetData></x:worksheet>"#;
        for text in [
            xml.to_string(),
            xml.replace("x:", "").replace("xmlns:x", "xmlns"),
        ] {
            for size in [1, 3, 15, 31, 2048] {
                let mut s = Scan::new("xl/worksheets/other.xml", text.len() as u64, 0).unwrap();
                for piece in text.as_bytes().chunks(size) {
                    s.push(piece)
                }
                let d = s.finish();
                assert_eq!(
                    (d.coverage, d.formulas, d.cells, d.v_na, d.styled_empty),
                    ("full", 1, 2, 1, 1)
                );
            }
        }
    }
    #[test]
    fn partial() {
        for text in [
            XML.replace("<c r=\"C1\"", "<c r=\"Z999\""),
            XML.replace("</sheetData>", ""),
            XML.replace("<row r=\"3\">", "<x:row r=\"3\">"),
        ] {
            let mut s = Scan::new("xl/worksheets/a.xml", text.len() as u64, 0).unwrap();
            s.push(text.as_bytes());
            assert_eq!(s.finish().coverage, "partial");
        }
    }
}
