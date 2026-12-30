//! Bounded evidence collected from formula text, independent of the function family.
//! Only syntactically complete references are observed. Nothing is evaluated or expanded.
use super::Span;
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet, HashMap};

const METRICS: [&str; 10] = [
    "formula",
    "external",
    "columns",
    "rows",
    "area",
    "structured",
    "dynamic",
    "direct",
    "multiple",
    "spill",
];
pub(super) const FORMULA: u16 = 1;
pub(super) const EXTERNAL: u16 = 2;
pub(super) const COLUMNS: u16 = 4;
pub(super) const ROWS: u16 = 8;
pub(super) const AREA: u16 = 16;
pub(super) const STRUCTURED: u16 = 32;
pub(super) const DYNAMIC: u16 = 64;
pub(super) const DIRECT: u16 = 128;
pub(super) const MULTIPLE: u16 = 256;
pub(super) const SPILL: u16 = 512;
const MAX_IDENTIFIERS: usize = 64;
const MAX_POSITIONS: usize = 128;
// Per template, still bounded by the 512-byte cache limit. Repeated
// arguments of nested functions can name the same moving row many times.
const MAX_CHANGES: usize = 32;
// A lower bound, not a dependency graph. Equal coordinates on different
// sheets count once. Release the bounded set before retaining the summary.
const MAX_LARGE_BOUNDS: usize = 1024;

// A small, per-sheet collection of repeated source coordinates. No edges or
// range expansion. A bit on a formula is idempotent even for nested calls.
const INPUT_LIMIT: usize = 128;
const INPUT_EXAMPLES: usize = 16;

#[derive(Default, Debug, Serialize)]
struct Input {
    // Before resolution: 0 = current sheet, otherwise 1 + target slot.
    id: usize,
    // A zero row means a whole column; zero column means a whole row.
    // Otherwise this particular cell is named or starts a rectangle.
    col: u32,
    row: u32,
    n: usize,
    conditional: usize,
    // First resolved linear exact search key per formula. Never include
    // a return column by merely sharing a formula with a search key.
    searches: usize,
    search_at: [usize; 2],
    at: [usize; 2],
}

#[derive(Default, Clone, Copy, Debug, PartialEq)]
pub(super) struct Evidence {
    inputs: u128,
    search_slot: u8, // 1-based, 0 means no proven key
    pub conditional: bool,
    pub flags: u16,
    pub count: u16,
    pub functions: u64,
    pub books: u64,
    pub qualified: u64,
    pub largest: Area,
    pub opaque: bool,
}

#[derive(Default, Clone, Copy, Debug, PartialEq, Serialize)]
pub(super) struct Area {
    pub start: [u32; 2],
    pub end: [u32; 2],
    pub size: u64,
}

#[derive(Default, Debug, Serialize)]
struct Target {
    id: usize,
    n: usize,
    col: usize,
    row: usize,
    #[serde(skip)]
    single: usize,
    #[serde(skip)]
    name: String,
}

#[derive(Default, Debug, Serialize)]
struct Function {
    name: String,
    n: usize,
    col: usize,
    row: usize,
}

#[derive(Default, Debug, Serialize)]
struct Position {
    col: usize,
    #[serde(flatten)]
    span: Span,
}

#[derive(Default, Debug, Serialize)]
struct Group {
    n: usize,
    positions: Vec<Position>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    common: Vec<(String, usize)>,
}

#[derive(Default, Debug, Serialize)]
pub(super) struct Summary {
    #[serde(skip)]
    deferred: Deferred,
    groups: BTreeMap<&'static str, Group>,
    pub tokens: usize,
    pub qualified: usize,
    pub other: usize,
    pub opaque: usize,
    pub unspecified: usize,
    pub clipped: bool,
    pub located: usize,
    #[serde(skip)]
    joint: HashMap<u64, usize>,
    pub functions_total: usize,
    pub without_call: usize,
    pub large_bounds: usize,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    inputs: Vec<Input>,
    pub inputs_limited: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) largest: Option<(Area, usize, usize)>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    targets: Vec<Target>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    books: Vec<Target>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    functions: Vec<Function>,
}

#[derive(Default)]
pub(super) struct Recorder {
    large_bounds: BTreeSet<[u32; 4]>,
    counts: [usize; METRICS.len()],
    called: Vec<[usize; 64]>,
    cols: Vec<(usize, [Span; METRICS.len()])>,
    ids: Vec<u8>,
    pub pool: Pool,
    sum: Summary,
}

#[derive(Default)]
pub(super) struct Pool {
    inputs: Vec<Input>,
    coordinates: BTreeMap<(usize, u32, u32), usize>,
    inputs_limited: bool,
    functions: Vec<Function>,
    qualified: Vec<Target>,
    books: Vec<Target>,
    clipped: bool,
}

impl Pool {
    fn input(&mut self, scope: Option<usize>, a: &Addr) -> u128 {
        let Some(id) = scope else { return 0 };
        let k = (id, a.c, a.r);
        if let Some(&slot) = self.coordinates.get(&k) {
            return 1 << slot;
        }
        let slot = self.inputs.len();
        if slot == INPUT_LIMIT {
            self.inputs_limited = true;
            return 0;
        }
        self.coordinates.insert(k, slot);
        self.inputs.push(Input {
            id,
            col: a.c,
            row: a.r,
            ..Default::default()
        });
        1 << slot
    }

    pub fn function(&mut self, raw: &[u8]) -> u64 {
        let mut s = raw;
        for p in [b"_xlfn.".as_slice(), b"_xlws.", b"_xll."] {
            if s.len() > p.len() && s[..p.len()].eq_ignore_ascii_case(p) {
                s = &s[p.len()..]
            }
        }
        if let Some(i) = self
            .functions
            .iter()
            .position(|f| f.name.as_bytes().eq_ignore_ascii_case(s))
        {
            return 1 << i;
        }
        if s.len() > 96 || self.functions.len() >= MAX_IDENTIFIERS {
            self.clipped = true;
            return 0;
        }
        let n = self.functions.len();
        let Ok(name) = std::str::from_utf8(s) else {
            return 0;
        };
        self.functions.push(Function {
            name: name.to_ascii_uppercase(),
            ..Default::default()
        });
        1 << n
    }
    fn target(&mut self, raw: &[u8]) -> u64 {
        if let Some(i) = self
            .qualified
            .iter()
            .position(|t| t.name.as_bytes().eq_ignore_ascii_case(raw))
        {
            return 1 << i;
        }
        if raw.len() > 192 || self.qualified.len() >= MAX_IDENTIFIERS {
            self.clipped = true;
            return 0;
        }
        let Ok(text) = std::str::from_utf8(raw) else {
            return 0;
        };
        let name = text.replace("''", "'").to_uppercase();
        if let Some(i) = self.qualified.iter().position(|t| t.name == name) {
            return 1 << i;
        }
        let i = self.qualified.len();
        self.qualified.push(Target {
            name,
            ..Default::default()
        });
        1 << i
    }
    fn book(&mut self, id: usize) -> u64 {
        if let Some(i) = self.books.iter().position(|t| t.id == id) {
            return 1 << i;
        }
        if self.books.len() >= MAX_IDENTIFIERS {
            self.clipped = true;
            return 0;
        }
        let n = self.books.len();
        self.books.push(Target {
            id,
            ..Default::default()
        });
        1 << n
    }
}

#[inline]
fn each(mut mask: u64, mut f: impl FnMut(usize)) {
    while mask != 0 {
        let id = mask.trailing_zeros() as usize;
        mask &= mask - 1;
        f(id);
    }
}
impl Recorder {
    pub fn area(&mut self, a: Area, r: usize, c: usize) {
        // Reuse observed rectangles. Only a bounded set of coordinate pairs
        // is needed to distinguish moving ranges from repeating the same ones.
        if a.size >= super::LARGE_AREA && self.large_bounds.len() < MAX_LARGE_BOUNDS {
            let ([x, y], [u, v]) = (a.start, a.end);
            self.large_bounds
                .insert([x.min(u), y.min(v), x.max(u), y.max(v)]);
        }
        if a.size > self.sum.largest.as_ref().map_or(0, |x| x.0.size) {
            self.sum.largest = Some((a, c, r))
        }
    }
    pub fn push(&mut self, r: usize, c: usize, n: usize, e: &Evidence) {
        let flags = e.flags | FORMULA;
        let sum = &mut self.sum;
        sum.tokens += n * usize::from(e.count);
        sum.opaque += n * e.opaque as usize;
        let mut inputs = e.inputs;
        while inputs != 0 {
            let slot = inputs.trailing_zeros() as usize;
            let a = &mut self.pool.inputs[slot];
            if slot + 1 == usize::from(e.search_slot) {
                if a.searches == 0 || (r, c) < (a.search_at[1], a.search_at[0]) {
                    a.search_at = [c, r]
                }
                a.searches += n;
            }
            if a.n == 0 || (r, c) < (a.at[1], a.at[0]) {
                a.at = [c, r]
            }
            a.n += n;
            a.conditional += n * usize::from(e.conditional);
            inputs &= inputs - 1;
        }
        sum.without_call += n * (e.functions == 0 && !e.opaque && !self.pool.clipped) as usize;
        if e.functions != 0 && self.called.is_empty() {
            self.called.resize(METRICS.len(), [0; 64])
        }
        each(e.functions, |i| {
            each(flags as u64, |m| self.called[m][i] += n);
            let f = &mut self.pool.functions[i];
            if f.n == 0 || (r, c) < (f.row, f.col) {
                f.col = c;
                f.row = r;
            }
            f.n += n;
        });
        if e.qualified != 0 {
            sum.qualified += n;
            sum.deferred.push(r, c, n, e);
            if !e.qualified.is_power_of_two() {
                if sum.joint.len() < 256 || sum.joint.contains_key(&e.qualified) {
                    *sum.joint.entry(e.qualified).or_default() += n;
                } else {
                    sum.clipped = true;
                }
            }
            each(e.qualified, |i| {
                let a = &mut self.pool.qualified[i];
                if a.n == 0 || (r, c) < (a.row, a.col) {
                    a.row = r;
                    a.col = c;
                }
                a.single += n * e.qualified.is_power_of_two() as usize;
                a.n += n;
            });
        }
        each(e.books, |i| {
            let a = &mut self.pool.books[i];
            if a.n == 0 || (r, c) < (a.row, a.col) {
                a.row = r;
                a.col = c;
            }
            a.n += n;
        });

        if self.ids.len() <= c {
            self.ids.resize((c + 1).next_power_of_two(), 0);
        }
        let id = &mut self.ids[c];
        if *id == 0 && self.cols.len() < MAX_POSITIONS {
            self.cols.push((c, Default::default()));
            *id = self.cols.len() as u8;
        }
        if *id != 0 {
            let spans = &mut self.cols[*id as usize - 1].1;
            each(flags as u64, |i| {
                spans[i].extend(r, n);
                self.counts[i] += n;
            });
            sum.located += n;
        } else {
            sum.clipped = true;
            each(flags as u64, |i| self.counts[i] += n);
        }
    }
    pub fn finish(self) -> Summary {
        let mut out = self.sum;
        out.large_bounds = self.large_bounds.len();
        out.clipped |= self.pool.clipped;
        for (i, name) in METRICS.iter().enumerate() {
            if self.counts[i] == 0 {
                continue;
            }
            let mut positions: Vec<_> = self
                .cols
                .iter()
                .filter(|(_, v)| v[i].n > 0)
                .map(|(c, v)| Position {
                    col: *c,
                    span: v[i],
                })
                .collect();
            positions.sort_unstable_by_key(|p| (std::cmp::Reverse(p.span.n), p.col));
            positions.truncate(6);
            let common = self
                .called
                .get(i)
                .map(|counts| common_calls(counts, &self.pool.functions))
                .unwrap_or_default();
            out.groups.insert(
                name,
                Group {
                    n: self.counts[i],
                    positions,
                    common,
                },
            );
        }
        out.functions = self.pool.functions;
        out.inputs = self.pool.inputs;
        out.inputs_limited = self.pool.inputs_limited;
        out.targets = self.pool.qualified;
        out.books = self.pool.books;
        out.books.sort_by_key(|x| std::cmp::Reverse(x.n));
        out.books.truncate(8);
        out
    }
}

// The preflight pass sees worksheet bytes before the workbook relationship map.
// Retain only bounded runs for cells with qualified references, then resolve their
// targets once. Never let unavailable positions reduce a proven sheet total.
#[derive(Debug)]
struct QualifiedRun {
    col: usize,
    r: usize,
    n: usize,
    mask: u64,
    functions: u64,
}

#[derive(Debug, Default)]
struct Deferred {
    runs: Vec<QualifiedRun>,
    last: HashMap<usize, usize>,
    overflow: bool,
}
impl Deferred {
    fn push(&mut self, r: usize, c: usize, n: usize, e: &Evidence) {
        if self.overflow {
            return;
        }
        if let Some(&k) = self.last.get(&c) {
            let prev = &mut self.runs[k];
            if prev.mask == e.qualified && prev.functions == e.functions && prev.r + prev.n == r {
                prev.n += n;
                return;
            }
        }
        if self.runs.len() >= 512 {
            self.overflow = true;
            self.runs.clear();
            self.last.clear();
            return;
        }
        self.last.insert(c, self.runs.len());
        self.runs.push(QualifiedRun {
            col: c,
            r,
            n,
            mask: e.qualified,
            functions: e.functions,
        })
    }
    fn group(&self, mask: u64, functions: &[Function], expect: usize) -> Option<Group> {
        if self.overflow || expect == 0 {
            return None;
        }
        let mut cols = BTreeMap::<usize, Span>::new();
        let mut counts = [0usize; 64];
        let mut n = 0;
        for item in &self.runs {
            if item.mask & mask == 0 {
                continue;
            }
            cols.entry(item.col).or_default().extend(item.r, item.n);
            n += item.n;
            each(item.functions, |i| counts[i] += item.n)
        }
        if n != expect {
            return None;
        }
        let mut positions: Vec<_> = cols
            .into_iter()
            .map(|(col, span)| Position { col, span })
            .collect();
        positions.sort_unstable_by_key(|p| (std::cmp::Reverse(p.span.n), p.col));
        positions.truncate(6);
        let common = common_calls(&counts, functions);
        Some(Group {
            n,
            positions,
            common,
        })
    }
}
fn common_calls(counts: &[usize; 64], functions: &[Function]) -> Vec<(String, usize)> {
    let mut v: Vec<_> = counts
        .iter()
        .enumerate()
        .filter(|(_, n)| **n > 0)
        .map(|(id, n)| (functions[id].name.clone(), *n))
        .collect();
    v.sort_by_key(|(_, n)| std::cmp::Reverse(*n));
    v
}

// Combine unique formula-cell counts before truncating any sheet's display list.
// Never present an apparently exact book-wide function count for partial input.
pub(super) fn frequent(sheets: &mut [super::Sheet]) -> BTreeMap<&'static str, (String, usize)> {
    let mut totals = BTreeMap::<&'static str, BTreeMap<String, usize>>::new();
    let mut complete = true;
    let mut all_other = true;
    for s in sheets {
        let r = &mut s.refs;
        complete &= s.coverage == "full" && !r.clipped && s.index > 0;
        all_other &= r.other == 0 || r.groups.contains_key("other");
        for (&key, group) in &mut r.groups {
            for (name, count) in &group.common {
                *totals
                    .entry(key)
                    .or_default()
                    .entry(name.clone())
                    .or_default() += *count;
            }
            group.common.truncate(3);
        }
    }
    if !complete {
        return BTreeMap::new();
    }
    if !all_other {
        totals.remove("other");
    }
    totals
        .into_iter()
        .filter_map(|(k, counts)| counts.into_iter().max_by_key(|(_, n)| *n).map(|v| (k, v)))
        .collect()
}

impl Summary {
    // The sheet order is known only after the mandatory package pass. Only count an
    // explicitly qualified range as inter-sheet when its target can be matched.
    pub fn resolve(&mut self, from: usize, order: &HashMap<String, usize>) {
        self.inputs.retain_mut(|a| {
            if a.n < 2 || from == 0 {
                return false;
            }
            a.id = if a.id == 0 {
                from
            } else {
                order
                    .get(&self.targets[a.id - 1].name)
                    .copied()
                    .unwrap_or(0)
            };
            a.id != 0
        });
        // Local and explicitly self-qualified forms may occur in one formula.
        // Keep the larger proven count; combining them could double count.
        self.inputs
            .sort_by_key(|a| (a.id, a.col, a.row, std::cmp::Reverse(a.n)));
        self.inputs.dedup_by_key(|a| (a.id, a.col, a.row));
        self.inputs.sort_by_key(|a| std::cmp::Reverse(a.n));
        self.inputs_limited |= self.inputs.len() > INPUT_EXAMPLES;
        self.inputs.truncate(INPUT_EXAMPLES);
        let mut others = 0u64;
        for (i, x) in self.targets.iter_mut().enumerate() {
            let Some(&id) = order.get(&x.name).filter(|&&id| id > 0) else {
                self.unspecified += x.n;
                continue;
            };
            if id != from && from != 0 {
                self.other += x.single;
                others |= 1 << i;
                x.id = id;
            }
            x.name.clear();
        }
        self.targets.retain(|x| x.id != 0);
        for (mask, n) in self.joint.drain() {
            if mask & others != 0 {
                self.other += n
            }
        }
        self.targets.sort_by_key(|x| std::cmp::Reverse(x.n));
        self.targets.truncate(8);
        if let Some(g) =
            std::mem::take(&mut self.deferred).group(others, &self.functions, self.other)
        {
            self.groups.insert("other", g);
        }
        self.functions.retain(|x| x.n > 0);
        self.functions_total = self.functions.len();
        self.functions.sort_by_key(|x| std::cmp::Reverse(x.n));
        self.functions.truncate(8);
    }
}

// A validated row number slot. Zero marks a standalone cell, positive and
// negative columns mark the first and second endpoint of a finite rectangle.
// Columns, scopes, constants, sheet names and strings remain literal.
#[derive(Default)]
pub(super) struct Slots {
    pub changes: Vec<(usize, usize, i32)>,
    pub fixed: Area,
}
impl Area {
    pub fn add(&mut self, start: [u32; 2], end: [u32; 2]) {
        let size =
            (u64::from(start[0].abs_diff(end[0])) + 1) * (u64::from(start[1].abs_diff(end[1])) + 1);
        if size > self.size {
            *self = Area { start, end, size }
        }
    }
}

fn word(c: u8) -> bool {
    c.is_ascii_alphanumeric() || c >= 0x80 || matches!(c, b'_' | b'.' | b'$' | b'\\' | b'?')
}
fn identifier(s: &[u8], mut i: usize) -> usize {
    while i < s.len() && word(s[i]) {
        i += 1
    }
    i
}
fn ws(s: &[u8], mut i: usize) -> usize {
    while i < s.len() && s[i].is_ascii_whitespace() {
        i += 1
    }
    i
}
fn quoted(s: &[u8], start: usize) -> Option<usize> {
    let q = s[start];
    let mut i = start + 1;
    while i < s.len() {
        if s[i] == q {
            if s.get(i + 1) != Some(&q) {
                return Some(i + 1);
            }
            i += 1;
        }
        i += 1;
    }
    None
}
fn bracket(s: &[u8], start: usize) -> Option<usize> {
    let mut level = 1;
    let mut i = start + 1;
    while i < s.len() {
        match s[i] {
            b'\'' => i += 1,
            b'[' => level += 1,
            b']' => {
                level -= 1;
                if level == 0 {
                    return Some(i + 1);
                }
            }
            _ => (),
        }
        i += 1;
    }
    None
}

#[derive(Clone, Copy, Default)]
struct Addr {
    c: u32,
    r: u32,
    offset: usize,
}
fn endpoint(s: &[u8]) -> Option<Addr> {
    if s.len() > 12 || s.is_empty() {
        return None;
    }
    let mut i = usize::from(s[0] == b'$');
    let mut a = Addr::default();
    while i < s.len() && s[i].is_ascii_alphabetic() {
        a.c = a.c * 26 + u32::from(s[i].to_ascii_uppercase() - b'@');
        if a.c > 16_384 {
            return None;
        }
        i += 1;
    }
    if i == s.len() {
        return (a.c != 0).then_some(a);
    }
    if s[i] == b'$' && a.c > 0 {
        i += 1
    }
    if i == s.len() || s.len() - i > 7 || s[i] == b'0' {
        return None;
    }
    a.offset = i;
    for &b in &s[i..] {
        if !b.is_ascii_digit() {
            return None;
        }
        a.r = a.r * 10 + (b - b'0') as u32;
    }
    (a.r <= 1_048_576).then_some(a)
}

enum Source<'a> {
    Local,
    Named(&'a [u8]),
    Book(usize),
}
fn qualifier(mut name: &[u8]) -> Option<Source<'_>> {
    if name.is_empty() {
        return None;
    }
    if let Some(left) = memchr::memchr(b'[', name) {
        let b = &name[left + 1..];
        let right = memchr::memchr(b']', b)?;
        let title = &b[..right];
        name = &b[right + 1..];
        if name.is_empty() || name.contains(&b':') || title.is_empty() {
            return None;
        }
        if title.iter().all(u8::is_ascii_digit) {
            if title.len() > 9 {
                return None;
            }
            let n = title
                .iter()
                .fold(0usize, |n, &d| n * 10 + usize::from(d - b'0'));
            if n != 0 {
                return Some(Source::Book(n));
            }
        } else {
            // Excel may expose a literal external book name. Never retain its text.
            return Some(Source::Book(0));
        }
    }
    if name.is_empty() || name.contains(&b':') || name.contains(&b'[') || name.contains(&b']') {
        None
    } else {
        Some(Source::Named(name))
    }
}
impl Evidence {
    fn observe(&mut self, source: Source<'_>, pool: &mut Pool) -> Option<usize> {
        self.flags |= DIRECT;
        self.count += 1;
        if self.count > 1 {
            self.flags |= MULTIPLE
        }
        match source {
            Source::Local => Some(0),
            Source::Book(n) => {
                self.flags |= EXTERNAL;
                self.books |= pool.book(n);
                None
            }
            Source::Named(name) => {
                let slot = pool.target(name);
                self.qualified |= slot;
                (slot != 0).then(|| slot.trailing_zeros() as usize + 1)
            }
        }
    }
}

fn visit(
    s: &[u8],
    start: usize,
    e: &mut Evidence,
    pool: &mut Pool,
    slots: &mut Slots,
    call: &mut impl FnMut(&[u8], &[u8]) -> Option<usize>,
    key: &mut Option<usize>,
) -> Option<usize> {
    let mut i = start;
    let mut source = Source::Local;
    let mut end;
    let mut opaque_scope = false;
    match s[i] {
        b'"' => return quoted(s, i),
        b'#' if s[i..]
            .get(..5)
            .is_some_and(|a| a.eq_ignore_ascii_case(b"#REF!")) =>
        {
            e.opaque = true;
            return Some(identifier(s, i + 5));
        }
        b'\'' => {
            end = quoted(s, i)?;
            let bang = ws(s, end);
            if s.get(bang) != Some(&b'!') {
                e.opaque = true;
                return Some(end);
            }
            if let Some(q) = qualifier(&s[i + 1..end - 1]) {
                source = q
            } else {
                opaque_scope = true
            }
            i = ws(s, bang + 1);
            end = identifier(s, i);
        }
        b'[' => {
            let close = bracket(s, i)?;
            let name_end = identifier(s, close);
            if s.get(name_end) != Some(&b'!') {
                e.flags |= STRUCTURED;
                return Some(close);
            }
            if let Some(q) = qualifier(&s[i..name_end]) {
                source = q
            } else {
                opaque_scope = true
            }
            i = ws(s, name_end + 1);
            end = identifier(s, i);
        }
        b if word(b) => {
            end = identifier(s, i);
            let next = ws(s, end);
            if s.get(next) == Some(&b'(') && b != b'$' && !b.is_ascii_digit() {
                let raw = &s[i..end];
                e.functions |= pool.function(raw);
                let mut name = raw;
                if raw.len() > 6 && raw[..6].eq_ignore_ascii_case(b"_xlfn.") {
                    name = &raw[6..]
                }
                if name.eq_ignore_ascii_case(b"INDIRECT") || name.eq_ignore_ascii_case(b"OFFSET") {
                    e.flags |= DYNAMIC
                }
                if let Some(offset) = call(raw, &s[next + 1..]) {
                    // One candidate per formula. Nested calls can't count
                    // twice even if they have different search columns.
                    key.get_or_insert(next + 1 + offset);
                }
                return Some(next + 1);
            }
            if s.get(next) == Some(&b'!') {
                if let Some(q) = qualifier(&s[i..end]) {
                    source = q
                } else {
                    opaque_scope = true
                }
                i = ws(s, next + 1);
                end = identifier(s, i);
            } else if s.get(next) == Some(&b'[') && next == end {
                e.flags |= STRUCTURED;
                return bracket(s, next);
            }
        }
        _ => return Some(i + 1),
    }

    let a = endpoint(&s[i..end]);
    let next = ws(s, end);
    if s.get(next) == Some(&b':') {
        let second = ws(s, next + 1);
        let last = identifier(s, second);
        let after = ws(s, last);
        if s.get(after) == Some(&b'!') {
            // A three-dimensional reference or two independently qualified endpoints.
            e.opaque = true;
            let right = identifier(s, ws(s, after + 1));
            if s.get(right) == Some(&b':') {
                return Some(identifier(s, right + 1));
            }
            return Some(right);
        }
        if last == second || s.get(after) == Some(&b'(') {
            e.opaque = true;
            return Some(second);
        }
        let b = endpoint(&s[second..last]);
        let (Some(a), Some(b)) = (a, b) else {
            e.opaque = true;
            return Some(last);
        };
        if opaque_scope || (a.r == 0) != (b.r == 0) || (a.c == 0) != (b.c == 0) {
            e.opaque = true;
            return Some(last);
        }
        let scope = e.observe(source, pool);
        if (a.r == 0 && a.c == b.c)
            || (a.c == 0 && a.r == b.r)
            || (a.c > 0 && a.r > 0 && s[i + a.offset - 1] == b'$')
        {
            let mask = pool.input(scope, &a);
            e.inputs |= mask;
            if a.r == 0 && mask != 0 && *key == Some(start) {
                e.search_slot = mask.trailing_zeros() as u8 + 1;
            }
        }
        if a.r == 0 {
            e.flags |= COLUMNS;
        } else if a.c == 0 {
            e.flags |= ROWS;
        } else {
            e.flags |= AREA;
            let p = [a.c, a.r];
            let q = [b.c, b.r];
            e.largest.add(p, q);
            if s.len() <= 512 && slots.changes.len() <= MAX_CHANGES - 2 {
                slots.changes.push((i + a.offset, end, a.c as i32));
                slots.changes.push((second + b.offset, last, -(b.c as i32)));
            } else {
                slots.fixed.add(p, q);
            }
        }
        return Some(last);
    }
    if opaque_scope {
        e.opaque = true;
    } else if let Some(a) = a.filter(|v| v.c != 0 && v.r != 0) {
        let scope = e.observe(source, pool);
        let fixed = s[i + a.offset - 1] == b'$';
        if fixed {
            e.inputs |= pool.input(scope, &a);
        }
        if s.get(end) == Some(&b'#') {
            e.flags |= SPILL
        }
        if !fixed && s.len() <= 512 && slots.changes.len() < MAX_CHANGES {
            slots.changes.push((i + a.offset, end, 0));
        }
    } else {
        let raw = &s[i..end];
        // Positive integer operands do not alter the reference shape. Equality
        // mode 0, decimals, sheet names, strings and non-numeric tokens stay literal.
        if i == start
            && raw.first().is_some_and(u8::is_ascii_digit)
            && a.is_some_and(|v| v.c == 0 && v.r > 0)
            && s.len() <= 512
            && slots.changes.len() < MAX_CHANGES
        {
            slots.changes.push((i, end, 0));
        }
        if !raw.is_empty()
            && !raw[0].is_ascii_digit()
            && !raw.eq_ignore_ascii_case(b"TRUE")
            && !raw.eq_ignore_ascii_case(b"FALSE")
        {
            // A name or local variable may depend on other cells. Never resolve it as A1.
            e.opaque = true
        }
    }
    Some(end.max(start + 1))
}

pub(super) fn scan(
    s: &[u8],
    pool: &mut Pool,
    slots: &mut Slots,
    mut call: impl FnMut(&[u8], &[u8]) -> Option<usize>,
) -> Evidence {
    let mut i = 0;
    let mut e = Evidence::default();
    let mut key = None;
    while i < s.len() {
        let Some(next) = visit(s, i, &mut e, pool, slots, &mut call, &mut key) else {
            e.opaque = true;
            break;
        };
        i = next;
    }
    e
}

#[cfg(test)]
mod tests {
    use super::*;
    fn parse(text: &str) -> Evidence {
        scan(
            text.as_bytes(),
            &mut Pool::default(),
            &mut Slots::default(),
            |_, _| None,
        )
    }
    #[test]
    fn addresses_are_independent_of_function_name() {
        let source = "新表!A2 + [17]Q1!$A$1";
        for expr in [
            source.to_string(),
            format!("FxLater({source})"),
            format!("_xlfn._xlws.FILTER({source})"),
        ] {
            let a = parse(&expr);
            assert_eq!(a.count, 2);
            assert_eq!(a.flags, EXTERNAL | DIRECT | MULTIPLE);
            assert_eq!(a.qualified.count_ones(), 1);
        }
        assert_eq!(parse("LOG10(23)+2.7E5+TRUE+NA()").flags, 0);
        assert_eq!(parse("XFD1048576+XFE1+A1048577+Tax_A1").count, 1);
    }
    #[test]
    fn mixed_references_and_literals() {
        let a = parse("SUM($XFD:$A,'One ''Q'''!$10:$11,Sheet!$D$14:C4)");
        assert_eq!(a.flags, DIRECT | MULTIPLE | ROWS | COLUMNS | AREA);
        assert_eq!(a.largest.size, 22);
        assert_eq!(parse(r#"INDIRECT("Data!C1:C100")"#).flags, DYNAMIC);
        assert_eq!(parse(r#"LEN("quoted ""[7]S!B:B""")"#).flags, 0);
        assert_eq!(parse("SUM(Table1[[#Data],[A1]])").flags, STRUCTURED);
        assert_eq!(parse("OFFSET(A1,1,2)").flags, DYNAMIC | DIRECT);
        assert_eq!(
            parse("'C:\\Draft\\[a.xlsx]2026'!A1#").flags,
            DIRECT | EXTERNAL | SPILL
        );
        assert_eq!(parse("[0]Local!C1").flags, DIRECT);
        assert!(parse("Jan:Dec!A1").opaque);
        assert!(parse("SheetOne!MyName").opaque);
    }
    #[test]
    fn only_verified_cross_sheet_targets_and_unique_cells() {
        let mut r = Recorder::default();
        for (i, s) in [
            "This!A1",
            "This!A2+There!A1+There!A2",
            "There!B7+'Two'!B8",
            "Unknown!A1+This!B8",
            "Unknown!A2+Two!C2",
            "[1]T!A1+[1]T!B2+[2]T!B3",
        ]
        .iter()
        .enumerate()
        {
            let e = scan(s.as_bytes(), &mut r.pool, &mut Slots::default(), |_, _| {
                None
            });
            r.push(i + 1, 1, 1, &e);
        }
        let mut out = r.finish();
        out.resolve(
            1,
            &HashMap::from([("THIS".into(), 1), ("THERE".into(), 2), ("TWO".into(), 3)]),
        );
        assert_eq!((out.qualified, out.other, out.unspecified), (5, 3, 2));
        assert_eq!(out.targets.len(), 2);
        assert_eq!(out.targets[0].n, 2);
        assert_eq!(out.books.len(), 2);
        assert_eq!(out.groups["external"].n, 1);
        let pos = &out.groups["other"].positions[0];
        assert_eq!(
            (pos.col, pos.span.n, pos.span.start, pos.span.end),
            (1, 3, 2, 3)
        );
    }
    #[test]
    fn input_coordinates_are_local_deduplicated_and_bounded() {
        let mut r = Recorder::default();
        for s in [
            "A:A+This!A:A+There!$B:$B+There!B:B+2:2",
            "There!$B:$B+There!B:B+This!A:A+2:2",
            "Unknown!C:C+[1]T!B:B+[1]T!$F$4+G1",
            "Unknown!C:C+[1]T!B:B+[1]T!$F$4+G1",
            "A:B+XFE:XFE+F$4+G1",
            r#"LEFT("W:W",2)+$F$4+G1"#,
        ] {
            let e = scan(s.as_bytes(), &mut r.pool, &mut Slots::default(), |_, _| {
                None
            });
            r.push(7, 3, 1, &e);
        }
        let mut out = r.finish();
        out.resolve(1, &HashMap::from([("THIS".into(), 1), ("THERE".into(), 2)]));
        let list: Vec<_> = out
            .inputs
            .iter()
            .map(|a| (a.id, a.col, a.row, a.n))
            .collect();
        assert_eq!(
            list,
            vec![(1, 0, 2, 2), (1, 1, 0, 2), (1, 6, 4, 2), (2, 2, 0, 2)]
        );
        assert!(!out.inputs_limited);

        let mut r = Recorder::default();
        for i in 1..=512 {
            let e = scan(
                format!("X${i}").as_bytes(),
                &mut r.pool,
                &mut Slots::default(),
                |_, _| None,
            );
            r.push(i, 1, 3, &e)
        }
        assert_eq!(r.pool.inputs.len(), INPUT_LIMIT);
        let mut out = r.finish();
        out.resolve(1, &HashMap::new());
        assert!(out.inputs_limited);
        assert_eq!(out.inputs.len(), INPUT_EXAMPLES);
    }

    #[test]
    fn only_stable_inputs_survive_fast_row_and_formula_reuse() {
        use super::super::Scan;
        let mut xml = String::from(
            r#"<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><sheetData>"#,
        );
        for r in 1..=201 {
            let y = if r == 71 { 71 } else { 1 };
            xml.push_str(&format!(r#"<row r="{r}"><c r="A{r}"><f>FUTURE(Data!$A${y}:B{r},X${y})</f></c><c r="B{r}"><f>SUMIFS(Data!C:C,Data!Z:Z,F{r})</f></c></row>"#));
        }
        xml.push_str("</sheetData></worksheet>");
        for chunk in [23, 101, 1024, 65536] {
            let mut scan = Scan::new("xl/worksheets/inputs.xml", xml.len() as u64, 0).unwrap();
            for part in xml.as_bytes().chunks(chunk) {
                scan.push(part)
            }
            let mut out = scan.finish().refs;
            out.resolve(1, &HashMap::from([("DATA".into(), 2)]));
            let list: Vec<_> = out
                .inputs
                .iter()
                .map(|a| (a.id, a.col, a.row, a.n, a.conditional))
                .collect();
            assert_eq!(
                list,
                vec![
                    (2, 3, 0, 201, 201),
                    (2, 26, 0, 201, 201),
                    (1, 24, 1, 200, 0),
                    (2, 1, 1, 200, 0)
                ]
            );
        }
    }

    #[test]
    fn only_local_linear_exact_keys_are_bound_to_the_matching_token() {
        use super::super::Scan;
        let mut xml = String::from(
            r#"<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><sheetData>"#,
        );
        for r in 1..=80 {
            let formulas = [
                format!("IFERROR(_xlfn.XLOOKUP(G{r}, 'Src Name'!$A:$A,'Src Name'!B:B,0),0)"),
                format!("MATCH(G{r},C:C,0)+MATCH(G{r},C:C,0)"),
                format!("_xlfn.XMATCH(G{r},D:D)"),
                format!("_xlfn.XLOOKUP(G{r},E:E,Z:Z,0,0,2)"),
                format!("_xlfn.XLOOKUP(G{r},[1]Other!F:F,H:H,0)"),
                format!("VLOOKUP(G{r},I:I,1,FALSE)"),
                format!("VLOOKUP(G{r},J:J,1,TRUE)"),
                format!("_xlfn.XLOOKUP(G{r},K1:K100,L1:L100)"),
                format!("IFERROR(MATCH(G{r},M:M,1),0)"),
            ];
            xml.push_str(&format!(r#"<row r="{r}">"#));
            for (k, f) in formulas.iter().enumerate() {
                let c = char::from(b'N' + k as u8);
                xml.push_str(&format!(r#"<c r="{c}{r}"><f>{f}</f></c>"#));
            }
            xml.push_str("</row>");
        }
        xml.push_str("</sheetData></worksheet>");
        for chunk in [23, 512, 65536] {
            let mut scan = Scan::new("xl/worksheets/keys.xml", xml.len() as u64, 0).unwrap();
            for part in xml.as_bytes().chunks(chunk) {
                scan.push(part)
            }
            let mut out = scan.finish().refs;
            out.resolve(1, &HashMap::from([("SRC NAME".into(), 2)]));
            let list: Vec<_> = out
                .inputs
                .iter()
                .filter(|a| a.searches > 0)
                .map(|a| (a.id, a.col, a.searches, a.search_at))
                .collect();
            assert_eq!(
                list,
                vec![
                    (1, 3, 80, [15, 1]),
                    (1, 4, 80, [16, 1]),
                    (1, 9, 80, [19, 1]),
                    (2, 1, 80, [14, 1])
                ]
            );
        }
    }

    #[test]
    fn moving_ranges_retain_the_correct_formula_cell_and_source() {
        use super::super::Scan;
        let mut rows = String::from(
            r#"<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main">"#,
        );
        rows.push_str("<sheetData>");
        for r in 1..=201 {
            let end = if r == 71 { 8039 } else { r };
            rows.push_str(&format!(r#"<row r="{r}"><c r="A{r}"><f>Future_Udf(Data!$A$1:B{end},F{r})</f></c><c r="D{r}"><f>SUM(A{r},X!A{r})</f></c></row>"#));
        }
        rows.push_str("</sheetData></worksheet>");
        for size in [19, 101, 1024, 65536] {
            let mut scanner = Scan::new("xl/worksheets/ranges.xml", rows.len() as u64, 0).unwrap();
            for part in rows.as_bytes().chunks(size) {
                scanner.push(part)
            }
            let mut s = scanner.finish();
            s.index = 1;
            s.refs
                .resolve(1, &HashMap::from([("X".into(), 1), ("DATA".into(), 2)]));
            let mut sheets = [s];
            let top = frequent(&mut sheets);
            let refs = &sheets[0].refs;
            assert_eq!(refs.other, 201);
            let (area, col, row) = refs.largest.unwrap();
            assert_eq!((area.size, col, row), (16078, 1, 71));
            assert_eq!(refs.groups["other"].positions[0].span.end, 201);
            assert_eq!(top["other"], ("FUTURE_UDF".to_string(), 201));
            assert_eq!(top["area"], ("FUTURE_UDF".to_string(), 201));
        }
    }
    #[test]
    fn large_bounds_are_normalized_bounded_and_do_not_count_smaller_ranges() {
        let mut recorder = Recorder::default();
        for (a, b) in [
            ([1, 1], [1, 9999]),
            ([1, 1], [2, 5000]),
            ([2, 5000], [1, 1]),
            ([1, 5000], [2, 1]),
        ] {
            let mut area = Area::default();
            area.add(a, b);
            recorder.area(area, 1, 1);
        }
        assert_eq!(recorder.large_bounds.len(), 1);
        for row in 1..=5000 {
            let mut area = Area::default();
            area.add([1, row], [1, row + 9999]);
            recorder.area(area, row as usize, 1);
        }
        assert_eq!(recorder.large_bounds.len(), MAX_LARGE_BOUNDS);
        assert_eq!(recorder.finish().large_bounds, MAX_LARGE_BOUNDS);
    }
    #[test]
    fn bounded_without_evaluating_or_expanding_ranges() {
        let mut r = Recorder::default();
        for i in 1..=400 {
            let s = format!("Custom_{i}([{i}]S!$A$1:$XFD$1048576)");
            let e = scan(s.as_bytes(), &mut r.pool, &mut Slots::default(), |_, _| {
                None
            });
            r.area(e.largest, i, i);
            r.push(i, i, 1, &e);
        }
        let out = r.finish();
        assert_eq!(out.groups["external"].n, 400);
        assert_eq!(out.largest.unwrap().0.size, 17_179_869_184u64);
        assert!(out.clipped);
        assert_eq!(out.groups["area"].positions.len(), 6);
        assert_eq!(out.books.len(), 8);
    }
}
