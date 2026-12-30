//! Check for worksheet opening defects independently of workbook names.
//! A negative byte probe can share the blank-style inflater. A positive
//! probe never authorizes an edit; confirm the XML path and original range.
use super::*;
use quick_xml::{NsReader, events::Event, name::ResolveResult};
use std::io::{BufRead, BufReader};

#[derive(Default)]
pub(super) struct Probe {
    bytes: u64,
    possible: bool,
    last: u8,
    pending: Vec<u8>,
}

impl Probe {
    pub(super) fn wrap<R: Read>(&mut self, input: R) -> impl Read {
        Probed(self, input)
    }
    pub(super) fn clean(&self, size: u64) -> bool {
        self.bytes == size && !self.possible && self.pending.is_empty()
    }
    pub(super) fn observe(&mut self, mut bytes: &[u8]) {
        self.bytes += bytes.len() as u64;
        // Finish a split tag first. A dense sheet can split another tag
        // even within this small prefix, so keep carrying it as needed.
        while !self.possible && !bytes.is_empty() {
            if self.pending.is_empty() {
                self.check(bytes);
                break;
            }
            let mut buf = std::mem::take(&mut self.pending);
            let take = bytes.len().min(512);
            buf.extend_from_slice(&bytes[..take]);
            self.check(&buf);
            bytes = &bytes[take..];
        }
    }
    fn check(&mut self, bytes: &[u8]) {
        for i in memchr::memchr2_iter(b'f', b'p', bytes) {
            let prev = if i == 0 { self.last } else { bytes[i - 1] };
            let rest = &bytes[i..];
            if bytes[i] == b'p' {
                if prev != b'o' {
                    continue;
                }
                if let Some(attr) = rest.strip_prefix(b"pies") {
                    // An ordinary non-zero copies attribute must not force
                    // an XML pass over a whole worksheet. Split/encoded
                    // values and anything less conclusive go to the parser.
                    if let Some(value) = attr.trim_ascii_start().strip_prefix(b"=")
                        && matches!(value.trim_ascii_start(), [b'\'' | b'"', b'1'..=b'9', ..])
                    {
                        continue;
                    }
                    self.possible = true;
                    break;
                }
                if !b"pies".starts_with(rest) {
                    continue;
                }
            } else {
                if !matches!(prev, b'<' | b':') {
                    continue;
                }
                if let Some(&next) = rest.get(1)
                    && next != b'>'
                    && !next.is_ascii_whitespace()
                {
                    continue;
                }
                if let Some(end) = memchr::memchr(b'>', rest) {
                    if end > 1
                        && !matches!(
                            rest[end - 1],
                            b'"' | b'\'' | b'/' | b' ' | b'\t' | b'\r' | b'\n'
                        )
                    {
                        self.possible = true;
                        break;
                    }
                    if rest[end - 1] == b'/' {
                        continue;
                    }
                    let body = rest[end + 1..].trim_ascii_start();
                    if body.starts_with(b"</") || body.starts_with(b"&quot;") {
                        continue;
                    }
                    if let Some(first) = body.first() {
                        if !matches!(first, b'=' | b'&' | b'<') {
                            continue;
                        }
                        self.possible = true;
                        break;
                    }
                }
            }
            if rest.len() > 256 {
                self.possible = true;
            } else {
                self.last = prev;
                self.pending.extend_from_slice(rest);
            }
            return;
        }
        self.last = bytes[bytes.len() - 1];
    }
}
struct Probed<'a, R>(&'a mut Probe, R);
impl<R: Read> Read for Probed<'_, R> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let n = self.1.read(buf)?;
        self.0.observe(&buf[..n]);
        Ok(n)
    }
}

#[derive(Default)]
pub(super) struct Patch {
    pub formulas: Vec<Range<usize>>,
    pub copies: Vec<Range<usize>>,
}

fn equals(raw: &[u8], start: usize, escaped: bool) -> Option<Range<usize>> {
    let text = raw.trim_ascii_start();
    let from = start + raw.len() - text.len();
    let len = if text.starts_with(b"=") {
        1
    } else if escaped && text.starts_with(b"&#") {
        let end = memchr::memchr(b';', text)? + 1;
        if quick_xml::escape::unescape(std::str::from_utf8(&text[..end]).ok()?).ok()? != "=" {
            return None;
        }
        end
    } else {
        return None;
    };
    let rest = text[len..].trim_ascii_start();
    (!rest.is_empty() && !rest.starts_with(b"=")).then_some(from..from + len)
}

fn parse(mut input: impl BufRead, size: u64, name: &str, s: &Sink) -> Result<Patch> {
    let base = if input.fill_buf()?.starts_with(b"\xef\xbb\xbf") {
        3
    } else {
        0
    };
    let mut reader = NsReader::from_reader(input);
    reader.config_mut().trim_text_start = true;
    let mut buf = Vec::new();
    let mut stack = Vec::new();
    let mut patch = Patch::default();
    let mut reported = 0;
    let mut formula = false;
    loop {
        buf.clear();
        let (ns, event) = reader.read_resolved_event_into(&mut buf)?;
        let valid = match ns {
            ResolveResult::Unbound => true,
            ResolveResult::Bound(n) => matches!(
                n.as_ref(),
                b"http://schemas.openxmlformats.org/spreadsheetml/2006/main"
                    | b"http://purl.oclc.org/ooxml/spreadsheetml/main"
            ),
            _ => false,
        };
        let end = base + reader.buffer_position() as usize;
        if size > BLOCK as u64 && (end - reported >= BLOCK || end as u64 == size && reported != end)
        {
            emit(s, "open-xml", name, end as u64, size, "bytes");
            reported = end;
        }
        match &event {
            Event::Start(e) | Event::Empty(e) => {
                let empty = matches!(event, Event::Empty(_));
                let tag = if valid {
                    match e.local_name().as_ref() {
                        b"worksheet" => "worksheet",
                        b"sheetData" => "sheetData",
                        b"row" => "row",
                        b"c" => "c",
                        b"f" => "f",
                        b"pageSetup" => "pageSetup",
                        _ => "",
                    }
                } else {
                    ""
                };
                if tag == "pageSetup" && stack == ["worksheet"] {
                    for a in e.attributes() {
                        let a = a?;
                        if a.key.as_ref() == b"copies"
                            && a.unescape_value()?.trim().parse::<u32>() == Ok(0)
                        {
                            // quick-xml borrows this raw attribute from the start tag.
                            let std::borrow::Cow::Borrowed(raw) = a.value else {
                                continue;
                            };
                            let offset = raw.as_ptr() as usize - e.as_ref().as_ptr() as usize;
                            let at = end - 1 - usize::from(empty) - e.len() + offset;
                            patch.copies.push(at..at + raw.len());
                        }
                    }
                }
                formula = !empty
                    && tag == "f"
                    && matches!(
                        stack.as_slice(),
                        ["worksheet", "sheetData", "row", "c"] | ["worksheet"]
                    )
                    && e.try_get_attribute("t")?.is_none_or(|a| {
                        matches!(a.value.as_ref(), b"normal" | b"shared" | b"array")
                    });
                if !empty {
                    stack.push(tag);
                }
            }
            Event::Text(t) if formula => {
                patch.formulas.extend(equals(t, end - t.len(), true));
                formula = false;
            }
            Event::CData(t) if formula => {
                patch.formulas.extend(equals(t, end - t.len() - 3, false));
                formula = false;
            }
            Event::End(_) => {
                stack.pop();
                formula = false;
            }
            Event::Eof => {
                return Ok(if stack.is_empty() {
                    patch
                } else {
                    Patch::default()
                });
            }
            _ => {}
        }
    }
}

mod scan;
pub(super) use scan::run;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_split_retains_candidates_and_skips_healthy_shared_formulas() {
        for (text, expected) in [
            ("<x:f t='normal'> =A1</x:f>", false),
            ("<f>&#61;2</f>", false),
            ("<pageSetup orientation='portrait' copies='0'/>", false),
            ("<f t='shared' si='2'/>", true),
            ("<f>A1=B1</f>", true),
            ("<f>&#x3D;SUM(A1:A2)</f>", false),
            ("<pageSetup copies='&#48;'/>", false),
        ] {
            for split in 0..=text.len() {
                let mut p = Probe::default();
                p.observe(&text.as_bytes()[..split]);
                p.observe(&text.as_bytes()[split..]);
                assert_eq!(p.clean(text.len() as u64), expected, "{text} at {split}");
            }
        }
    }
}
