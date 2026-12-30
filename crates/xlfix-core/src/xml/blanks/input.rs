//! Bounded worksheet sections, addresses and workbook-local styles.
use super::*;
use anyhow::bail;
use memchr::memmem::Finder;
use quick_xml::{
    Reader,
    events::{BytesStart, Event},
};
use std::io::BufRead;
use std::str::from_utf8;

fn address(s: &str) -> Result<Point> {
    let n = s.bytes().take_while(u8::is_ascii_uppercase).count();
    ensure!((1..=3).contains(&n), "invalid column");
    let col = s[..n]
        .bytes()
        .fold(0, |v, b| v * 26 + usize::from(b - b'@'));
    let digits = &s[n..];
    ensure!(
        !digits.starts_with('0') && digits.bytes().all(|b| b.is_ascii_digit()),
        "invalid row"
    );
    let row = digits.parse()?;
    ensure!(col <= MAX_COL && row <= MAX_ROW, "outside worksheet");
    Ok((col, row))
}

pub(super) fn bounds(s: &str) -> Result<(Point, Point)> {
    let (a, b) = s.split_once(':').unwrap_or((s, s));
    let (lo, hi) = (address(a)?, address(b)?);
    ensure!(lo.0 <= hi.0 && lo.1 <= hi.1, "reversed range");
    Ok((lo, hi))
}

pub(super) fn xf(value: &str, count: usize) -> Result<usize> {
    ensure!(value.bytes().all(|b| b.is_ascii_digit()), "invalid XF");
    let id = value.parse()?;
    ensure!(id < count, "unknown cell XF");
    Ok(id)
}

fn attr(e: &BytesStart, key: &str) -> Result<String> {
    Ok(e.try_get_attribute(key)?
        .context("missing attribute")?
        .unescape_value()?
        .into_owned())
}

fn part(z: &mut Archive<'_>, name: &str) -> Result<String> {
    let mut f = z.by_name(name)?;
    ensure!(f.size() <= 1 << 20, "metadata exceeds 1 MiB");
    let mut xml = String::new();
    f.read_to_string(&mut xml)?;
    Ok(xml)
}

pub(super) fn styles(mut src: impl BufRead) -> Result<usize> {
    let mut xml = String::new();
    src.by_ref().take((4 << 20) + 1).read_to_string(&mut xml)?;
    ensure!(xml.len() <= 4 << 20, "large stylesheet");
    let doc = Document::parse(&xml)?;
    let root = doc.root_element();
    ensure!(
        root.has_tag_name((NS, "styleSheet")),
        "unsupported stylesheet"
    );
    let mut tables = root.children().filter(|e| e.has_tag_name((NS, "cellXfs")));
    let table = tables.next().context("no cellXfs")?;
    ensure!(tables.next().is_none(), "duplicate cellXfs");
    let mut count = 0;
    for n in table.children().filter(|n| n.is_element()) {
        ensure!(n.has_tag_name((NS, "xf")), "bad cellXfs");
        count += 1;
    }
    ensure!(
        count > 0
            && table
                .attribute("count")
                .is_none_or(|v| v.parse() == Ok(count)),
        "invalid cellXfs count"
    );
    Ok(count)
}

pub(in crate::xml) fn letters(mut col: usize) -> String {
    let mut out = String::new();
    while col > 0 {
        col -= 1;
        out.insert(0, (b'A' + (col % 26) as u8) as char);
        col /= 26;
    }
    out
}

pub(super) fn relationships(
    z: &mut Archive<'_>,
    name: &str,
) -> Result<(Vec<String>, Option<String>)> {
    let mut refs = vec![];
    let mut vml = None;
    let path = format!(
        "xl/worksheets/_rels/{}.rels",
        name.rsplit('/').next().unwrap()
    );
    if z.index_for_name(&path).is_some() {
        let rels = part(z, &path)?;
        let doc = Document::parse(&rels)?;
        for rel in doc.root_element().children().filter(|n| n.is_element()) {
            let kind = rel.attribute("Type").context("missing relationship type")?;
            let kind = kind.rsplit('/').next().unwrap();
            if kind == "hyperlink" || kind == "printerSettings" {
                continue;
            }
            ensure!(
                rel.attribute("TargetMode") != Some("External"),
                "external relationship"
            );
            let t = rel
                .attribute("Target")
                .and_then(|t| t.strip_prefix("../"))
                .context("unsupported target")?;
            let xml = part(z, &format!("xl/{t}"))?;
            let doc = Document::parse(&xml)?;
            match kind {
                "comments" => {
                    ensure!(
                        doc.root_element().has_tag_name((NS, "comments")),
                        "bad comments"
                    );
                    for c in doc
                        .descendants()
                        .filter(|n| n.has_tag_name((NS, "comment")))
                    {
                        refs.push(
                            c.attribute("ref")
                                .context("comment without address")?
                                .to_owned(),
                        );
                    }
                }
                "vmlDrawing" => {
                    for c in doc.descendants().filter(|n| n.has_tag_name("ClientData")) {
                        ensure!(c.attribute("ObjectType") == Some("Note"), "unsupported VML");
                        let index = |key: &str| -> Result<usize> {
                            Ok(c.children()
                                .find(|n| n.has_tag_name(key))
                                .and_then(|n| n.text())
                                .context("unlocated note")?
                                .trim()
                                .parse()?)
                        };
                        let (col, row) = (index("Column")?, index("Row")?);
                        ensure!(col < MAX_COL && row < MAX_ROW, "bad note");
                        refs.push(format!("{}{}", letters(col + 1), row + 1));
                    }
                    ensure!(vml.is_none(), "duplicate note drawing");
                    vml = Some(
                        rel.attribute("Id")
                            .context("missing drawing id")?
                            .to_owned(),
                    );
                }
                _ => bail!("unsupported relationship {kind}"),
            }
        }
    }
    Ok((refs, vml))
}

pub(super) struct Input<'a, R> {
    src: R,
    buf: Vec<u8>,
    at: usize,
    fetched: u64,
    size: u64,
    name: &'a str,
    stage: &'static str,
    sink: &'a Sink<'a>,
}

impl<R: Read> Input<'_, R> {
    fn pos(&self) -> u64 {
        self.fetched - (self.buf.len() - self.at) as u64
    }

    fn section(&mut self, stop: &memchr::memmem::Finder) -> Result<Option<&[u8]>> {
        loop {
            if let Some(n) = stop.find(&self.buf[self.at..]) {
                let start = self.at;
                self.at += n + stop.needle().len();
                return Ok(Some(&self.buf[start..self.at]));
            }
            let left = self.buf.len() - self.at;
            if left == BLOCK || self.fetched == self.size {
                return Ok(None);
            }
            self.buf.copy_within(self.at.., 0);
            self.at = 0;
            let n = (self.size - self.fetched).min((BLOCK - left) as u64) as usize;
            self.buf.resize(left + n, 0);
            self.src.read_exact(&mut self.buf[left..])?;
            self.fetched += n as u64;
            emit(
                self.sink,
                self.stage,
                self.name,
                self.fetched,
                self.size,
                "bytes",
            );
        }
    }
}

impl<'a, R: Read> Input<'a, R> {
    pub(super) fn new(
        src: R,
        size: u64,
        name: &'a str,
        sink: &'a Sink<'a>,
        stage: &'static str,
    ) -> Self {
        Self {
            src,
            size,
            name,
            sink,
            stage,
            buf: Vec::new(),
            at: 0,
            fetched: 0,
        }
    }
    pub(super) fn header(&mut self) -> Result<Vec<u8>> {
        let mut head = self
            .section(&Finder::new(b"<sheetData"))?
            .context("missing sheetData")?
            .to_vec();
        head.extend_from_slice(
            self.section(&Finder::new(b">"))?
                .context("incomplete sheetData")?,
        );
        Ok(head)
    }
    pub(super) fn row(&mut self) -> Result<&[u8]> {
        static CLOSE: std::sync::LazyLock<Finder<'static>> =
            std::sync::LazyLock::new(|| Finder::new(b"</row>"));
        static OPEN: std::sync::LazyLock<Finder<'static>> =
            std::sync::LazyLock::new(|| Finder::new(b">"));
        let start = self.section(&OPEN)?.context("missing row")?;
        let len = start.len();
        if start.ends_with(b"/>") {
            return Ok(&self.buf[self.at - len..self.at]);
        }
        self.at -= len;
        self.section(&CLOSE)?.context("missing or oversized row")
    }
    pub(super) fn footer(mut self) -> Result<Vec<u8>> {
        let remaining = self.size - self.pos();
        ensure!(remaining <= BLOCK as u64, "oversized worksheet footer");
        let mut end = self.buf.split_off(self.at);
        self.src.take(BLOCK as u64 + 1).read_to_end(&mut end)?;
        ensure!(end.len() as u64 == remaining, "short XML");
        if self.fetched < self.size {
            emit(
                self.sink, self.stage, self.name, self.size, self.size, "bytes",
            );
        }
        Ok(end)
    }
}
#[derive(Default)]
pub(super) struct Row {
    pub number: usize,
    pub cells: Vec<Cell>,
    pub style: Option<usize>,
    pub insert: usize,
    pub style_value: Option<Range<usize>>,
    pub spans: Option<Range<usize>>,
    pub bare: bool,
    pub ordinary: bool,
    pub formulas: Vec<String>,
}
pub(super) struct Cell {
    pub col: usize,
    pub blank: Option<usize>,
    pub style: Option<usize>,
    pub range: Range<usize>,
}

// Common producer spelling. Consume the complete tag or leave it to the XML
// reader. In particular a formula, value, extra attribute or bad coordinate
// must never be classified by the fast path.
fn simple(raw: &[u8], digits: &[u8], count: usize) -> Option<(usize, usize, usize)> {
    let rest = raw.strip_prefix(b"<c r=\"")?;
    let mut col = 0;
    let mut n = 0;
    while n < 3 && rest.get(n)?.is_ascii_uppercase() {
        col = col * 26 + (rest[n] - 64) as usize;
        n += 1;
    }
    let rest = rest[n..].strip_prefix(digits)?.strip_prefix(b"\" s=\"")?;
    let mut style = 0;
    let mut i = 0;
    while i < 8 && rest.get(i)?.is_ascii_digit() {
        style = style * 10 + (rest[i] - 48) as usize;
        i += 1;
    }
    if i == 0 || style >= count || !rest[i..].starts_with(b"\"/>") {
        return None;
    }
    Some((col, style, raw.len() - rest.len() + i + 3))
}

impl Row {
    // Consecutive producer-style blanks often share every byte after the
    // column letters. Verify the complete suffix (row number, XF, closing
    // delimiter) and advance the XML reader only once for the whole group.
    fn simple_cells(
        &mut self,
        raw: &[u8],
        start: usize,
        digits: &[u8],
        count: usize,
        right: usize,
        prev: &mut usize,
    ) -> Result<usize> {
        let Some((mut col, xf, n)) = simple(&raw[start..], digits, count) else {
            return Ok(0);
        };
        let mut at = start;
        let letters = if col <= 26 {
            1
        } else if col <= 702 {
            2
        } else {
            3
        };
        let suffix = &raw[start + 6 + letters..start + n];
        loop {
            ensure!(col > *prev && col <= right, "invalid column");
            *prev = col;
            self.cells.push(Cell {
                col,
                blank: Some(xf),
                style: Some(xf),
                range: at..at + n,
            });
            at += n;
            let Some(tag) = raw[at..].get(..n) else { break };
            if !tag.starts_with(b"<c r=\"") || &tag[6 + letters..] != suffix {
                break;
            }
            col = match &tag[6..6 + letters] {
                [a @ b'A'..=b'Z'] => usize::from(a - 64),
                [a @ b'A'..=b'Z', b @ b'A'..=b'Z'] => {
                    usize::from(a - 64) * 26 + usize::from(b - 64)
                }
                [a @ b'A'..=b'Z', b @ b'A'..=b'Z', c @ b'A'..=b'Z'] => {
                    (usize::from(a - 64) * 26 + usize::from(b - 64)) * 26 + usize::from(c - 64)
                }
                _ => break,
            };
        }
        Ok(at - start)
    }

    pub fn parse(&mut self, raw: &[u8], count: usize, right: usize) -> Result<()> {
        let mut reader = Reader::from_reader(raw);
        let mut empty_row = false;
        let tag = loop {
            match reader.read_event()? {
                Event::Start(e) if e.name().as_ref() == b"row" => break e,
                Event::Empty(e) if e.name().as_ref() == b"row" => {
                    empty_row = true;
                    break e;
                }
                Event::Text(t) if t.iter().all(u8::is_ascii_whitespace) => {}
                _ => bail!("invalid row"),
            }
        };
        let digits = attr(&tag, "r")?;
        ensure!(
            !digits.starts_with('0') && digits.bytes().all(|b| b.is_ascii_digit()),
            "invalid row index"
        );
        self.number = digits.parse()?;
        self.cells.clear();
        self.formulas.clear();
        self.style = None;
        self.spans = None;
        self.ordinary = true;
        let insert = reader.buffer_position() as usize - 1;
        self.insert = insert;
        self.style_value = None;
        self.bare = true;
        let mut custom = false;
        for a in tag.attributes() {
            let a = a?;
            self.bare &= matches!(a.key.as_ref(), b"r" | b"spans");
            match a.key.as_ref() {
                b"r" => {}
                b"spans" => {
                    let p = (a.key.as_ref().as_ptr() as usize)
                        .checked_sub(raw.as_ptr() as usize)
                        .context("invalid span")?;
                    let v = (a.value.as_ptr() as usize)
                        .checked_sub(raw.as_ptr() as usize)
                        .context("invalid span")?;
                    let end = v + a.value.len() + 1;
                    ensure!(
                        p > 0 && end <= insert && raw[p - 1].is_ascii_whitespace(),
                        "bad spans"
                    );
                    self.spans = Some(p - 1..end);
                }
                b"s" => {
                    self.style = Some(xf(from_utf8(&a.value)?, count)?);
                    let v = (a.value.as_ptr() as usize)
                        .checked_sub(raw.as_ptr() as usize)
                        .context("invalid row style")?;
                    ensure!(v + a.value.len() < insert, "bad style");
                    self.style_value = Some(v..v + a.value.len());
                }
                b"customFormat" => {
                    custom = matches!(a.value.as_ref(), b"1" | b"true");
                    self.ordinary &= custom;
                }
                b"xmlns" => bail!("namespace override"),
                b"x14ac:dyDescent" | b"ht" | b"customHeight" | b"hidden" | b"outlineLevel"
                | b"collapsed" => {}
                _ => self.ordinary = false,
            }
        }
        self.ordinary &= self.style.is_some() == custom;
        if empty_row {
            self.ordinary = false;
            return Ok(());
        }
        let mut prev = 0;
        let mut depth = 0usize;
        loop {
            let start = reader.buffer_position() as usize;
            if depth == 0 {
                let n =
                    self.simple_cells(raw, start, digits.as_bytes(), count, right, &mut prev)?;
                if n != 0 {
                    reader.stream().consume(n);
                    continue;
                }
            }
            let (col, style, empty) = {
                let ev = reader.read_event()?;
                let empty = matches!(ev, Event::Empty(_));
                match ev {
                    Event::End(e) if depth == 0 && e.name().as_ref() == b"row" => break,
                    Event::End(_) if depth > 0 => {
                        depth -= 1;
                        continue;
                    }
                    Event::Text(t) if depth > 0 || t.iter().all(u8::is_ascii_whitespace) => {
                        continue;
                    }
                    Event::Empty(e) | Event::Start(e) if depth > 0 => {
                        if e.name().as_ref() == b"f" {
                            if let Some(a) = e.try_get_attribute("ref")? {
                                self.formulas.push(a.unescape_value()?.into_owned());
                            }
                        } else {
                            ensure!(
                                matches!(e.name().as_ref(), b"v" | b"is" | b"t" | b"r"),
                                "unknown cell content"
                            );
                        }
                        depth += usize::from(!empty);
                        continue;
                    }
                    Event::Empty(e) | Event::Start(e) if e.name().as_ref() == b"c" => {
                        let (mut col, mut style, mut plain) = (None, None, empty);
                        for a in e.attributes() {
                            let a = a?;
                            match a.key.as_ref() {
                                b"r" => {
                                    let (x, y) = address(from_utf8(&a.value)?)?;
                                    ensure!(y == self.number, "wrong cell row");
                                    col = Some(x);
                                }
                                b"s" => style = Some(xf(from_utf8(&a.value)?, count)?),
                                b"xmlns" => bail!("namespace override"),
                                _ => plain = false,
                            }
                        }
                        depth = usize::from(!empty);
                        (col.context("implicit address")?, style, plain)
                    }
                    _ => bail!("unsupported row content"),
                }
            };
            ensure!(col > prev && col <= right, "invalid column");
            prev = col;
            let blank = style.filter(|_| empty);
            self.cells.push(Cell {
                col,
                blank,
                style,
                range: start..reader.buffer_position() as usize,
            });
        }
        ensure!(
            reader.buffer_position() == raw.len() as u64,
            "unexpected row boundary"
        );
        Ok(())
    }
}
