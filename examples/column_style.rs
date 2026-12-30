//! Read-only column-style experiment. Run with cargo run --release --example
//! column_style -- [--min-mib N] [--full-scan] sample/workbook15.xlsx.
//! No changes to the production planner.
#[path = "column_style/fast.rs"]
mod fast;
#[path = "column_style/model.rs"]
mod model;
#[path = "column_style/probe.rs"]
mod probe;
#[path = "column_style/shared.rs"]
mod shared;
#[cfg(test)]
#[path = "column_style/tests.rs"]
mod tests;

use anyhow::{Context, Result, bail, ensure};
use model::{Candidate, Cell, MAX_COL, MAX_ROW, Point, Sheet};
use quick_xml::{
    Reader,
    events::{BytesStart, Event},
};
use roxmltree::Document;
use std::{
    fs::File,
    io::{BufRead, BufReader, Read},
    str::from_utf8,
};
use zip::ZipArchive;

const NS: &str = "http://schemas.openxmlformats.org/spreadsheetml/2006/main";
const DEFAULT_MIB: u64 = 8;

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

fn bounds(s: &str) -> Result<(Point, Point)> {
    let (a, b) = s.split_once(':').unwrap_or((s, s));
    let (lo, hi) = (address(a)?, address(b)?);
    ensure!(lo.0 <= hi.0 && lo.1 <= hi.1, "reversed range");
    Ok((lo, hi))
}

fn protect(sheet: &mut Sheet, refs: &str) -> Result<()> {
    ensure!(!refs.trim().is_empty(), "empty reference");
    for s in refs.split_ascii_whitespace() {
        let (a, b) = bounds(s)?;
        sheet.protect(a.0, b.0);
    }
    Ok(())
}

fn xf(value: &str, count: usize) -> Result<usize> {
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

fn cell(e: &BytesStart, r: usize, empty: bool, bytes: u64, count: usize) -> Result<Cell> {
    let (mut col, mut style, mut simple) = (None, None, empty);
    for a in e.attributes() {
        let a = a?;
        match a.key.as_ref() {
            b"r" => {
                let (x, y) = address(from_utf8(&a.value)?)?;
                ensure!(r == y, "cell in wrong row");
                col = Some(x);
            }
            b"s" => style = Some(xf(from_utf8(&a.value)?, count)?),
            b"xmlns" => bail!("cell namespace override"),
            _ => simple = false,
        }
    }
    Ok(Cell {
        col: col.context("implicit address")?,
        blank: style.filter(|_| simple),
        bytes,
    })
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Report {
    pub(crate) start: usize,
    pub(crate) bottom: usize,
    pub(crate) candidates: Vec<Candidate>,
}

fn scan(src: impl BufRead, count: usize, protected: &[String], vml: bool) -> Result<Report> {
    let mut reader = Reader::from_reader(src);
    let mut buf = vec![];
    let mut sheet: Option<Sheet> = None;
    let mut bottom = 0;
    let mut seen_data = false;
    let mut in_data = false;
    let mut root = false;
    let mut ended = false;
    let mut row = None;
    let mut cells = vec![];
    let mut template = fast::Template::default();
    let mut depth = 0;
    loop {
        buf.clear();
        let offset = reader.buffer_position();
        let event = reader.read_event_into(&mut buf)?;
        let empty = matches!(event, Event::Empty(_));
        match event {
            Event::Eof => break,
            Event::End(e) => {
                depth -= 1;
                match e.name().as_ref() {
                    b"row" => {
                        let (r, ordinary) = row.take().context("unmatched row")?;
                        let s = sheet.as_mut().context("missing dimension")?;
                        let pos = reader.buffer_position();
                        let end = template.extend(reader.stream(), pos, r, bottom)?;
                        s.rows(r, end, ordinary, &cells)?;
                        cells.clear();
                    }
                    b"sheetData" => in_data = false,
                    b"worksheet" => ended = true,
                    _ => {}
                }
            }
            Event::Empty(e) | Event::Start(e) => {
                let level = depth;
                depth += usize::from(!empty);
                let name = e.name();
                let tag = name.as_ref();
                if tag == b"worksheet" {
                    ensure!(
                        !root && level == 0 && attr(&e, "xmlns")? == NS,
                        "unsupported root"
                    );
                    root = true;
                    continue;
                }
                ensure!(root && !ended, "outside worksheet");
                if tag == b"c" {
                    ensure!(
                        level == 3 && in_data && cells.len() < MAX_COL,
                        "misplaced cell"
                    );
                    let (r, _) = row.context("missing row")?;
                    let parsed = cell(&e, r, empty, reader.buffer_position() - offset, count)?;
                    template.cell(&e, parsed.blank.is_some());
                    cells.push(parsed);
                    continue;
                }
                ensure!(
                    e.try_get_attribute("xmlns")?.is_none(),
                    "namespace override"
                );
                if tag == b"dimension" {
                    ensure!(level == 1 && sheet.is_none(), "bad dimension");
                    let (first, last) = bounds(&attr(&e, "ref")?)?;
                    bottom = last.1;
                    sheet = Some(Sheet::new(first, last));
                    continue;
                }
                match tag {
                    b"sheetPr" | b"tabColor" | b"outlinePr" | b"pageSetUpPr" | b"sheetViews"
                    | b"sheetView" | b"pane" | b"selection" | b"sheetFormatPr" | b"cols"
                    | b"mergeCells" | b"dataValidations" | b"hyperlinks" | b"phoneticPr"
                    | b"pageMargins" | b"pageSetup" | b"printOptions" | b"headerFooter"
                    | b"oddHeader" | b"oddFooter" | b"evenHeader" | b"evenFooter"
                    | b"filterColumn" | b"filters" | b"filter" | b"customFilters"
                    | b"customFilter" | b"cfRule" | b"formula" | b"formula1" | b"formula2"
                        if !in_data =>
                    {
                        continue;
                    }
                    b"legacyDrawing" if vml && !in_data => continue,
                    b"v" | b"is" | b"t" | b"r" if in_data && level >= 4 => continue,
                    _ => {}
                }
                let s = sheet.as_mut().context("missing dimension")?;
                match tag {
                    b"col" if !seen_data && level == 2 => {
                        let old = e
                            .try_get_attribute("style")?
                            .map(|a| xf(from_utf8(&a.value)?, count))
                            .transpose()?;
                        s.define(attr(&e, "min")?.parse()?, attr(&e, "max")?.parse()?, old)?;
                    }
                    b"sheetData" if !seen_data && level == 1 && !empty => {
                        seen_data = true;
                        in_data = true;
                    }
                    b"row" if in_data && level == 2 => {
                        let r = attr(&e, "r")?.parse()?;
                        ensure!((1..=bottom).contains(&r), "invalid row number");
                        let mut ordinary = true;
                        for a in e.attributes() {
                            let a = a?;
                            if a.key.as_ref() == b"s" {
                                xf(from_utf8(&a.value)?, count)?;
                            }
                            ordinary &= matches!(a.key.as_ref(), b"r" | b"spans");
                        }
                        if empty {
                            s.row(r, ordinary, &[])?;
                        } else {
                            template.begin(&e, r, ordinary, offset);
                            row = Some((r, ordinary));
                        }
                    }
                    b"f" if in_data && level == 4 => {
                        if let Some(a) = e.try_get_attribute("ref")? {
                            protect(s, &a.unescape_value()?)?;
                        }
                    }
                    b"mergeCell" | b"autoFilter" | b"hyperlink" | b"sortState"
                    | b"sortCondition"
                        if !in_data =>
                    {
                        protect(s, &attr(&e, "ref")?)?
                    }
                    b"conditionalFormatting" | b"dataValidation" if !in_data => {
                        protect(s, &attr(&e, "sqref")?)?
                    }
                    _ => bail!("unsupported element {}", from_utf8(tag)?),
                }
            }
            Event::DocType(_) | Event::CData(_) => bail!("unsupported XML"),
            _ => {}
        }
    }
    ensure!(ended && depth == 0 && seen_data, "incomplete worksheet");
    let mut s = sheet.context("missing sheet")?;
    for refs in protected {
        protect(&mut s, refs)?;
    }
    Ok(Report {
        start: s.start,
        bottom,
        candidates: s.finish()?,
    })
}

fn part(z: &mut ZipArchive<File>, name: &str) -> Result<String> {
    let mut f = z.by_name(name)?;
    ensure!(f.size() <= 1 << 20, "metadata exceeds 1 MiB");
    let mut xml = String::new();
    f.read_to_string(&mut xml)?;
    Ok(xml)
}

fn styles(src: impl BufRead) -> Result<usize> {
    // A large styleSheet can have a very small cellXfs table.
    let mut reader = Reader::from_reader(src);
    let mut buf = Vec::new();
    let (mut depth, mut count) = (0usize, 0usize);
    let (mut root, mut inside, mut seen) = (false, false, false);
    let mut declared = None;
    loop {
        buf.clear();
        let event = reader.read_event_into(&mut buf)?;
        let empty = matches!(event, Event::Empty(_));
        match event {
            Event::Eof => break,
            Event::Start(e) | Event::Empty(e) => {
                if depth == 0 {
                    ensure!(
                        !root && e.name().as_ref() == b"styleSheet" && attr(&e, "xmlns")? == NS,
                        "unsupported styles"
                    );
                    root = true;
                } else if depth == 1 && e.name().as_ref() == b"cellXfs" {
                    ensure!(
                        !seen && !empty && e.try_get_attribute("xmlns")?.is_none(),
                        "invalid cellXfs"
                    );
                    if let Some(a) = e.try_get_attribute("count")? {
                        declared = Some(from_utf8(&a.value)?.parse::<usize>()?);
                    }
                    inside = true;
                    seen = true;
                } else if inside && depth == 2 {
                    ensure!(
                        e.name().as_ref() == b"xf" && e.try_get_attribute("xmlns")?.is_none(),
                        "unexpected XF child"
                    );
                    count += 1;
                }
                depth += usize::from(!empty);
            }
            Event::End(_) => {
                depth -= 1;
                if depth == 1 {
                    inside = false;
                }
            }
            Event::DocType(_) => bail!("unsupported XML"),
            _ => {}
        }
    }
    ensure!(
        depth == 0 && count > 0 && declared.is_none_or(|n| n == count),
        "missing or inconsistent cellXfs"
    );
    Ok(count)
}

// This hint only schedules the pass. Occasional ordinary rows near the top
// of a data-heavy sheet are a poor reason to bypass the cheap suffix proof.
fn prefer_full_scan(prefix: &[u8]) -> bool {
    let mut ordinary = 0;
    let mut rows = 0;
    for at in memchr::memmem::find_iter(prefix, b"<row ").take(64) {
        let rest = &prefix[at + 1..];
        let Some(n) = memchr::memchr(b'>', rest) else {
            break;
        };
        let Ok(tag) = from_utf8(&rest[..n]) else {
            return false;
        };
        rows += 1;
        if BytesStart::from_content(tag, 3)
            .attributes()
            .all(|a| a.is_ok_and(|a| matches!(a.key.as_ref(), b"r" | b"spans")))
        {
            ordinary += 1;
        }
    }
    ordinary * 2 > rows
}

// A decompressor may legally return a short read (often smaller than a row).
// Fill one bounded block before sampling the prefix or matching whole rows.
struct Blocks<R>(R);

impl<R: Read> Read for Blocks<R> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let mut used = 0;
        while used < buf.len() {
            match self.0.read(&mut buf[used..]) {
                Ok(0) => break,
                Ok(n) => used += n,
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(e) => return Err(e),
            }
        }
        Ok(used)
    }
}

// Cache the validation result once per archive, including a malformed style table.
pub(crate) type Xfs = std::cell::OnceCell<Result<usize>>;

pub(crate) fn inspect(
    z: &mut ZipArchive<File>,
    name: &str,
    xfs: &Xfs,
    companion: Option<&mut shared::Companion<'_>>,
    full_scan: bool,
) -> Result<Option<Report>> {
    let mut edge = None;
    if !full_scan {
        let entry = z.by_name(name)?;
        let size = entry.size();
        let mut input = BufReader::with_capacity(16 << 10, Blocks(entry));
        match probe::header(input.fill_buf()?) {
            Some(probe::Header::NoEligibleColumn) => {
                // The companion still needs every original byte, including the header.
                if let Some(other) = companion {
                    other(&mut input, size)?;
                }
                return Ok(None);
            }
            Some(probe::Header::CheckEdge(check)) => edge = Some(check),
            None => {}
        }
    }
    let count = *xfs
        .get_or_init(|| styles(BufReader::new(z.by_name("xl/styles.xml")?)))
        .as_ref()
        .map_err(|err| anyhow::anyhow!("{err}"))?;
    let mut refs = vec![];
    let mut vml = false;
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
                        let col = c
                            .children()
                            .find(|n| n.has_tag_name("Column"))
                            .and_then(|n| n.text())
                            .context("unlocated note")?
                            .trim()
                            .parse::<usize>()?;
                        ensure!(col < MAX_COL, "bad note");
                        refs.push(format!("{}1", letters(col + 1)));
                    }
                    vml = true;
                }
                _ => bail!("unsupported relationship {kind}"),
            }
        }
    }
    let entry = z.by_name(name)?;
    let size = entry.size();
    let mut input = BufReader::with_capacity(1 << 20, Blocks(entry));
    if full_scan || prefer_full_scan(input.fill_buf()?) {
        if let Some(other) = companion {
            return shared::paired(input, size, other, |raw| scan(raw, count, &refs, vml))
                .map(Some);
        }
        return scan(input, count, &refs, vml).map(Some);
    }
    let excluded = {
        let mut probe = probe::Probe::new(input, size);
        probe.missing_edge = edge;
        if let Some(other) = companion {
            other(&mut probe, size)?;
        } else {
            drain(&mut probe, size)?;
        }
        ensure!(probe.complete(), "incomplete worksheet");
        ensure!(probe.missing_edge.is_none(), "dimension mismatch");
        probe.rules_out()
    };
    if excluded {
        return Ok(None);
    }
    scan(
        BufReader::with_capacity(1 << 20, Blocks(z.by_name(name)?)),
        count,
        &refs,
        vml,
    )
    .map(Some)
}

fn drain(src: &mut (dyn Read + Send), _: u64) -> Result<()> {
    let mut bytes = vec![0; 1 << 20];
    while src.read(&mut bytes)? != 0 {}
    Ok(())
}

fn letters(mut col: usize) -> String {
    let mut out = String::new();
    while col > 0 {
        col -= 1;
        out.insert(0, (b'A' + (col % 26) as u8) as char);
        col /= 26;
    }
    out
}

fn show(report: Report) {
    let mut pending = report.candidates.as_slice();
    if pending.is_empty() {
        println!("no candidates");
    }
    while let Some(c) = pending.first() {
        let n = pending
            .iter()
            .enumerate()
            .take_while(|(i, d)| d.col == c.col + i && d.old == c.old && d.target == c.target)
            .count();
        let (group, rest) = pending.split_at(n);
        let cells: u64 = group.iter().map(|d| d.savings.cells).sum();
        let bytes: u64 = group.iter().map(|d| d.savings.bytes).sum();
        let dense = cells == (report.bottom - report.start) as u64 * n as u64;
        let effect = if c.old == c.target {
            "reuse".to_owned()
        } else if report.bottom == MAX_ROW {
            "promote (last worksheet row reached)".to_owned()
        } else {
            format!("promote (new default from row {})", report.bottom + 1)
        };
        println!(
            "{} {}{}:{}{} XF {} -> {} cells={cells} xml_bytes={bytes} {effect}",
            if dense { "rectangle" } else { "sparse within" },
            letters(c.col),
            report.start,
            letters(c.col + n - 1),
            report.bottom - 1,
            c.old,
            c.target
        );
        pending = rest;
    }
}

fn main() -> Result<()> {
    let mut args = std::env::args().skip(1).peekable();
    let mib = if args.next_if(|s| s == "--min-mib").is_some() {
        args.next()
            .context("missing --min-mib value")?
            .parse::<u64>()?
    } else {
        DEFAULT_MIB
    };
    let limit = mib.checked_mul(1 << 20).context("threshold too large")?;
    let full_scan = args.next_if(|s| s == "--full-scan").is_some();
    ensure!(
        args.peek().is_some(),
        "column_style [--min-mib N] [--full-scan] INPUT..."
    );
    for file in args {
        let mut z = ZipArchive::new(File::open(&file)?)?;
        let mut sheets = vec![];
        for i in 0..z.len() {
            let f = z.by_index_raw(i)?;
            if f.name().starts_with("xl/worksheets/")
                && f.name().ends_with(".xml")
                && f.size() > limit
            {
                sheets.push(f.name().to_owned());
            }
        }
        let xfs = Xfs::new();
        for name in sheets {
            println!("{file} {name}");
            match inspect(&mut z, &name, &xfs, None, full_scan) {
                Ok(Some(r)) => show(r),
                Ok(None) => println!("no candidates (prefilter only)"),
                Err(e) => println!("skip: {e}"),
            }
        }
    }
    Ok(())
}
