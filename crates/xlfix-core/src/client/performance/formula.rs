//! Syntactic evidence only. Never follows a source, expands a range or evaluates a function.
use super::references::{self, Evidence, Pool, Slots};
#[derive(Default, Clone, Copy, Debug, PartialEq)]
pub(super) struct Facts {
    pub refs: Evidence,
    pub lookup: bool,
    pub cross: bool,
    pub vertical: bool,
    pub v_exact: bool,
    pub v_whole: bool,
    pub matched: bool,
    pub sumifs: u32,
    pub exact: bool,
    pub whole: bool,
    pub source: u32,
    pub aggregates: u32,
    pub col_aggregates: u32,
    pub ext_aggregates: u32,
    pub volatile: bool,
    pub unresolved: bool,
}

fn col(mut s: &[u8]) -> Option<u32> {
    s = s.strip_prefix(b"$").unwrap_or(s);
    if !(1..=3).contains(&s.len()) || !s.iter().all(u8::is_ascii_alphabetic) {
        return None;
    }
    let n = s
        .iter()
        .fold(0, |n, c| n * 26 + u32::from(c.to_ascii_uppercase() - b'@'));
    (n <= 16384).then_some(n)
}

fn a1(s: &[u8]) -> Option<bool> {
    let mut s = s.strip_prefix(b"$").unwrap_or(s);
    let start = s.iter().take_while(|c| c.is_ascii_alphabetic()).count();
    col(&s[..start])?;
    s = &s[start..];
    if s.is_empty() {
        return Some(true);
    }
    s = s.strip_prefix(b"$").unwrap_or(s);
    if s.is_empty() || s.len() > 7 || !s.iter().all(u8::is_ascii_digit) {
        return None;
    }
    let r = s.iter().fold(0, |n, c| n * 10 + u32::from(*c - b'0'));
    (1..=1048576).contains(&r).then_some(false)
}

// Recognize only one direct A1 reference. A bracket alone can be a table field.
// Return (external workbook index or 0, pair of entire columns).
fn reference(s: &[u8]) -> Option<(u32, bool)> {
    let s = s.trim_ascii();
    let (mut source, mut addr) = (0, s);
    if let Some(i) = memchr::memrchr(b'!', s) {
        let mut q = s[..i].trim_ascii();
        addr = s[i + 1..].trim_ascii();
        if let Some(inner) = q.strip_prefix(b"'") {
            q = inner.strip_suffix(b"'")?;
            let mut k = 0;
            while k < q.len() {
                if q[k] == b'\'' {
                    if q.get(k + 1) != Some(&b'\'') {
                        return None;
                    }
                    k += 1;
                }
                k += 1;
            }
        } else if q.iter().any(|c| b" +-*/&,:()=<>\"'".contains(c)) {
            return None;
        }
        if let Some(t) = q.strip_prefix(b"[") {
            let end = memchr::memchr(b']', t)?;
            if end == 0 || end > 9 || !t[..end].iter().all(u8::is_ascii_digit) {
                return None;
            }
            source = t[..end]
                .iter()
                .fold(0, |n, c| n * 10 + u32::from(*c - b'0'));
            q = &t[end + 1..];
        }
        if q.is_empty() || q.iter().any(|c| b"[]:".contains(c)) {
            return None;
        }
    }
    let whole = if let Some(i) = memchr::memchr(b':', addr) {
        let x = a1(addr[..i].trim_ascii())?;
        if x != a1(addr[i + 1..].trim_ascii())? {
            return None;
        }
        x
    } else {
        if a1(addr)? {
            return None;
        }
        false
    };
    Some((source, whole))
}

// Stop at the first unquoted separator at depth zero. Escaped quotes are paired.
fn argument(s: &[u8]) -> Option<(&[u8], &[u8], bool)> {
    let mut depth = 0;
    let mut quote = 0;
    let mut k = 0;
    while k < s.len() {
        let b = s[k];
        if quote != 0 {
            if b == quote {
                if s.get(k + 1) == Some(&b) {
                    k += 1;
                } else {
                    quote = 0;
                }
            }
        } else {
            match b {
                b'\'' | b'"' => quote = b,
                b'(' | b'{' | b'[' => depth += 1,
                b',' | b')' if depth == 0 => {
                    return Some((s[..k].trim_ascii(), &s[k + 1..], b == b')'));
                }
                b')' | b'}' | b']' if depth > 0 => depth -= 1,
                _ => {}
            }
        }
        k += 1;
    }
    None
}

fn eq(s: &[u8], v: &[u8]) -> bool {
    s.eq_ignore_ascii_case(v)
}

// A nonempty result locates the second argument of a local, exact
// whole-column search. The reference scanner will bind that same token.
fn call(name: &[u8], mut rest: &[u8], out: &mut Facts) -> Option<usize> {
    let length = rest.len();
    let name = if name.len() >= 6 && eq(&name[..6], b"_xlfn.") {
        &name[6..]
    } else {
        name
    };
    let v = eq(name, b"VLOOKUP");
    let x = eq(name, b"XLOOKUP");
    let m = eq(name, b"XMATCH") || eq(name, b"MATCH");
    let lookup = v || x || m || eq(name, b"HLOOKUP");
    let sum = [
        b"SUMIFS".as_slice(),
        b"COUNTIFS",
        b"AVERAGEIFS",
        b"SUMIF",
        b"COUNTIF",
        b"AVERAGEIF",
        b"MAXIFS",
        b"MINIFS",
    ]
    .iter()
    .any(|s| eq(name, s));
    if !lookup && !sum {
        out.volatile |= [
            b"INDIRECT".as_slice(),
            b"OFFSET",
            b"NOW",
            b"TODAY",
            b"RAND",
            b"RANDBETWEEN",
        ]
        .iter()
        .any(|s| eq(name, s));
        return None;
    }
    if sum {
        out.aggregates += 1;
        out.sumifs += eq(name, b"SUMIFS") as u32;
    }
    let mut whole = false;
    let mut external = false;
    let mut exact = x || eq(name, b"XMATCH");
    let mut ref_id = 0;
    let mut key_start = None;
    let mut linear = true;
    for i in 1..=255 {
        let previous = rest;
        let Some((arg, tail, last)) = argument(rest) else {
            out.unresolved = true;
            return None;
        };
        rest = tail;
        if (lookup && i == 2)
            || (sum
                && if eq(name, b"COUNTIFS") {
                    i % 2 == 1
                } else if eq(name, b"SUMIF") || eq(name, b"AVERAGEIF") || eq(name, b"COUNTIF") {
                    i == 1 || i == 3
                } else {
                    i == 1 || i % 2 == 0
                })
        {
            if let Some((id, all)) = reference(arg) {
                whole |= all;
                external |= id != 0;
                ref_id = id;
                if lookup && (v || m || x) && id == 0 && all {
                    key_start = Some(length - previous.trim_ascii_start().len());
                }
            } else if lookup {
                out.unresolved = true;
            }
        }
        if lookup
            && i == (if m {
                3
            } else if x {
                5
            } else {
                4
            })
        {
            exact = eq(arg, b"0") || (!m && !x && (eq(arg, b"FALSE") || eq(arg, b"FALSE()")));
        }
        if (x && i == 6 || eq(name, b"XMATCH") && i == 4)
            && !(arg.is_empty() || eq(arg, b"1") || eq(arg, b"-1"))
        {
            linear = false;
        }
        if last {
            if sum {
                out.col_aggregates += u32::from(whole);
                out.ext_aggregates += u32::from(external);
            } else {
                out.lookup = true;
                if external {
                    out.source = if !out.cross || out.source == ref_id {
                        ref_id
                    } else {
                        0
                    };
                    out.cross = true;
                    out.vertical |= v;
                    out.v_exact |= v && exact;
                    out.v_whole |= v && whole;
                    out.matched |= m;
                    out.exact |= exact;
                    out.whole |= whole;
                }
            }
            return if exact && linear { key_start } else { None };
        }
    }
    out.unresolved = true;
    None
}

// Convert decoded formula byte positions back to the original XML, retaining
// every entity as an exact literal. A numeric entity or one crossing a variable
// position disables reuse; the ordinary scanner still has the decoded facts.
fn link_slots(raw: &[u8], text: &[u8], slots: &mut Slots) -> Option<()> {
    if raw.len() > 512 {
        return None;
    }
    let (mut original, mut decoded) = (0, 0);
    for (start, end, _) in &mut slots.changes {
        while decoded < *start {
            if raw.get(original) == Some(&b'&') {
                let tail = &raw[original..];
                let skip = if tail.starts_with(b"&amp;") {
                    5
                } else if tail.starts_with(b"&lt;") || tail.starts_with(b"&gt;") {
                    4
                } else if tail.starts_with(b"&quot;") || tail.starts_with(b"&apos;") {
                    6
                } else {
                    return None;
                };
                original += skip;
            } else {
                if raw.get(original)? != text.get(decoded)? {
                    return None;
                }
                original += 1;
            }
            decoded += 1;
        }
        let last = original + *end - *start;
        if raw.get(original..last)? != text.get(*start..*end)? {
            return None;
        }
        decoded = *end;
        *start = original;
        *end = last;
        original = last;
    }
    Some(())
}

fn decode(body: &[u8], pool: &mut Pool, slots: &mut Slots) -> Facts {
    let mut out = Facts::default();
    let Some(text) = (body.len() <= 8192)
        .then(|| std::str::from_utf8(body).ok())
        .flatten()
        .and_then(|x| quick_xml::escape::unescape(x).ok())
    else {
        out.unresolved = true;
        out.refs.opaque = true;
        return out;
    };
    let mut calls = 0;
    out.refs = references::scan(text.as_bytes(), pool, slots, |name, tail| {
        calls += 1;
        if calls <= 128 {
            call(name, tail, &mut out)
        } else {
            out.unresolved = true;
            None
        }
    });
    if out.lookup {
        // A literal may set linear vs binary search. It must not move
        // with an address digit, even if its value happens to equal the row.
        slots.changes.retain(|&(start, _, col)| {
            col != 0 || (start > 0 && text.as_bytes()[start - 1].is_ascii_alphabetic())
        });
    }
    if text.len() != body.len() && link_slots(body, text.as_bytes(), slots).is_none() {
        slots.changes.clear();
    }
    // At least one whole-column conditional call without a direct external
    // range. This is formula-level co-occurrence, not an argument binding.
    out.refs.conditional = out.col_aggregates > out.ext_aggregates;
    out
}

// Store a bounded template per column. Match only validated row slots.
// Recompute every variable rectangle and keep all other text byte-for-byte fixed.
#[derive(Default)]
pub(super) struct Pattern {
    text: Vec<u8>,
    slots: Slots,
    pub known: Facts,
}
impl Pattern {
    pub fn matches(&mut self, mut s: &[u8]) -> bool {
        if self.text.is_empty() || s.len() > 512 {
            return false;
        }
        if self.slots.changes.is_empty() {
            return self.text == s;
        }
        let mut prev = 0;
        let mut area = references::Area::default();
        let mut first = [0, 0];
        for &(start, end, col) in &self.slots.changes {
            let Some(rest) = s.strip_prefix(&self.text[prev..start]) else {
                return false;
            };
            let mut n = 0;
            while n < rest.len() && rest[n].is_ascii_digit() {
                n += 1;
                if n > 7 {
                    return false;
                }
            }
            if n == 0 || rest[0] == b'0' || (n == 7 && &rest[..n] > b"1048576".as_slice()) {
                return false;
            }
            if col != 0 {
                // A pinned first row is part of the input evidence. Neither the
                // pattern cache nor a repeated XML row may silently move it.
                if col > 0 && self.text[start - 1] == b'$' && rest[..n] != self.text[start..end] {
                    return false;
                }
                let row = rest[..n]
                    .iter()
                    .fold(0u32, |acc, b| acc * 10 + (b - b'0') as u32);
                if col > 0 {
                    first = [col as u32, row]
                } else {
                    area.add(first, [(-col) as u32, row])
                }
            }
            prev = end;
            s = &rest[n..];
        }
        if s != &self.text[prev..] {
            return false;
        }
        // Untracked ranges follow the last variable slot. Preserve first-on-tie.
        if self.slots.fixed.size > area.size {
            area = self.slots.fixed;
        }
        self.known.refs.largest = area;
        true
    }
    // Transfer only variable slots which equal the current row. On subsequent rows
    // the whole XML row (including every other digit) must compare equal.
    // Return whether a rectangle of invariant size already crosses the limit.
    pub fn positions(
        &self,
        s: &[u8],
        digits: &[u8],
        offset: usize,
        out: &mut Vec<usize>,
        mut variable: impl FnMut([u32; 2], [u32; 2]),
    ) -> bool {
        if self.slots.changes.is_empty() {
            return self.known.refs.largest.size >= super::LARGE_AREA;
        }
        let mut fixed = self.slots.fixed;
        let mut p = [0u32; 2];
        let (mut old, mut at) = (0, 0);
        for &(start, end, col) in &self.slots.changes {
            at += start - old;
            let first = at;
            while at < s.len() && s[at].is_ascii_digit() {
                at += 1
            }
            let relative =
                s.get(first..at) == Some(digits) && !(col > 0 && self.text[start - 1] == b'$');
            if relative {
                out.push(first + offset)
            }
            if col != 0 {
                let y = if relative {
                    0
                } else {
                    s[first..at]
                        .iter()
                        .fold(0u32, |n, b| 10 * n + (b - b'0') as u32)
                };
                // Only ranges with one moving endpoint can change area. Record
                // zero as the placeholder, which is never a valid Excel row.
                if col > 0 {
                    p = [col as u32, y]
                } else if (p[1] == 0) != relative {
                    variable(p, [(-col) as u32, y])
                } else {
                    // Either neither row moves, or both move together.
                    fixed.add(p, [(-col) as u32, y]);
                }
            }
            old = end;
        }
        fixed.size >= super::LARGE_AREA
    }

    pub fn reset(&mut self, s: &[u8], pool: &mut Pool) {
        self.slots.changes.clear();
        self.slots.fixed = Default::default();
        let result = decode(s, pool, &mut self.slots);
        self.text.clear();
        if s.len() <= 512 {
            self.text.extend_from_slice(s);
        }
        self.known = result;
    }
}

#[cfg(test)]
fn facts(s: &[u8]) -> Facts {
    decode(s, &mut Pool::default(), &mut Slots::default())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn direct_arguments() {
        let p = facts(br#"IFERROR(VLOOKUP(A9,'[12]X, Y''s'!$B:$D,3,FALSE),0)"#);
        assert!(p.vertical && p.whole && p.exact && p.source == 12);
        for text in [
            br#"VLOOKUP([3]X!A1,B:C,2,0)"#.as_slice(),
            br#"VLOOKUP(A1,Tab[Q],1,0)"#,
            br#"IF(1,&quot;VLOOKUP(A1,[1]T!A:B,1,0)&quot;,A1)"#,
            br#"VLOOKUP(A1,INDEX([1]T!C:D,1),1,0)"#,
            b"VLOOKUP(A1,[0]T!A:C,2,0)",
            b"MYVLOOKUP(A1,[7]T!A:B,1,0)",
        ] {
            assert!(!facts(text).cross);
        }
        let p = facts(b"SUMIFS($Z:$Z,F:F,A2)+COUNTIFS([2]T!C3:C5,B5)");
        assert_eq!(
            (p.aggregates, p.col_aggregates, p.ext_aggregates),
            (2, 1, 1)
        );
        let p = facts(b"_xlfn.XLOOKUP(A1,[8]T!D7:D8,T!A7:A8)");
        assert!(p.cross && !p.vertical && !p.whole && p.exact);
    }
    #[test]
    fn nested_rows_reuse_addresses_but_keep_search_modes_literal() {
        let mut pool = Pool::default();
        let mut pat = Pattern::default();
        let nested = |r| format!("SUM({}Z$1)", format!("IF(A{r}&gt;0,B{r},C{r}),").repeat(8));
        pat.reset(nested(9).as_bytes(), &mut pool);
        assert!(pat.matches(nested(1000).as_bytes()));
        assert!(!pat.matches(nested(1000).replace("Z$1", "Z$2").as_bytes()));
        pat.reset(b"XLOOKUP(H2,A:A,B:B,0,0,1)", &mut pool);
        assert!(pat.matches(b"XLOOKUP(H21,A:A,B:B,0,0,1)"));
        assert!(!pat.matches(b"XLOOKUP(H22,A:A,B:B,0,0,2)"));
        pat.reset(b"XMATCH(H21,A:A,0,-2)", &mut pool);
        assert!(!pat.matches(b"XMATCH(H22,A:A,0,-1)"));
    }
    #[test]
    fn cached_rows_match_full_decoding_with_literals_and_xml() {
        let mut pool = Pool::default();
        let mut cached: Vec<Pattern> = (0..6).map(|_| Pattern::default()).collect();
        let mut hits = 0;
        for r in 1..2049 {
            let x = (r * 113) % 2047 + 1;
            let mode = usize::from(r % 7 != 0);
            for (pat, raw) in cached.iter_mut().zip([
                format!("MAX({x},SUMPRODUCT(Data!A{r}:A{x},'Monthly 1'!C{r}:D{x}))+1"),
                format!("SUMIF(A:A,&quot;&gt;&quot;&amp;B{r},C1:C{x})"),
                format!("VLOOKUP(B{r},[3]X!A:D,3,{mode})"),
                format!("Udf223(A{r},&quot;A{x}&quot;,42)"),
                format!("IF(A{r}&lt;7,'A &amp; B'!F{x},'Weekly'!G{x})"),
                format!("SUM('Data'!A{r}:XFD1048576,B{x},1:5,[8]Q!B:B)"),
            ]) {
                if pat.matches(raw.as_bytes()) {
                    hits += 1
                } else {
                    pat.reset(raw.as_bytes(), &mut pool)
                }
                let full = decode(raw.as_bytes(), &mut pool, &mut Slots::default());
                assert_eq!(pat.known, full);
            }
        }
        assert!(hits > 7500);
    }
    #[test]
    fn cache_invalidation() {
        let mut pat = Pattern::default();
        let mut pool = Pool::default();
        for s in [
            "VLOOKUP(B2,[1]X!B:C,2,0)",
            "VLOOKUP(B9912,[1]X!B:C,2,0)",
            "VLOOKUP(B9912,[7]X!B:C,2,1)",
            "VLOOKUP(B6,C:D,2,0)",
            "INDIRECT(&quot;A&quot;&amp;ROW())+A93",
            "INDIRECT(&quot;A&quot;&amp;ROW())+A1002",
            "SUMIF(B:B,&quot;&gt;&quot;&amp;B3,Y1:Y38)",
            "SUMIF(B:B,&quot;&gt;&quot;&amp;B9,Y1:Y1500)",
            "MAX(30,SUMPRODUCT(Data!A1:A37,Other!A1:A37))",
            "MAX(1500,SUMPRODUCT(Data!A380:A1500,Other!A379:A1300))",
            "VLOOKUP(A4,[2]T!C:D,2,1)",
            "VLOOKUP(A7,[2]T!C:D,1,0)",
            "MAX(A1,B5:C9,[2]Data!$D$1:$E$30)",
            "MAX(A3,B15:C501,[2]Data!$D$1:$E$3)",
            "MAX(A12,B121:C121,[2]Data!$D$1:$E$4)",
            "MAX(A12,B121:C1048577,[2]Data!$D$1:$E$4)",
            "MAX(A12,B121:C10,[2]Data!$D$1:$E$4)",
            "SUM(A9:A10,B1:B9,C11:C20,D3:D7,E1:E9)",
            "SUM(A9:A10,B1:B9,C11:C18,D3:D7,E1:E9)",
        ] {
            if !pat.matches(s.as_bytes()) {
                pat.reset(s.as_bytes(), &mut pool);
            }
            assert_eq!(
                pat.known,
                decode(s.as_bytes(), &mut pool, &mut Slots::default())
            );
        }
    }
}
