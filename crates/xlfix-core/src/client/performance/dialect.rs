//! Fallback only for prefixed/reordered worksheet XML. Canonicalize one bounded
//! row in memory. This is diagnostic input only, never a package edit.
use memchr::{memmem, memrchr};
use quick_xml::{
    Reader,
    events::{BytesStart, Event},
};

#[derive(Default)]
pub(super) struct Dialect {
    pub prefix: String,
    pub row: Vec<u8>,
    pub close: Vec<u8>,
    pub buf: Vec<u8>,
}

impl Dialect {
    pub fn locate(&mut self, raw: &[u8]) -> Option<usize> {
        if let Some(pos) = memmem::find(raw, b"<sheetData") {
            return Some(pos);
        }
        let end = memmem::find(raw, b":sheetData")? + 1;
        let pos = memrchr(b'<', &raw[..end])?;
        let q = &raw[pos + 1..end - 1];
        if q.is_empty()
            || q.len() > 64
            || !q
                .iter()
                .all(|c| c.is_ascii_alphanumeric() || b"_-.".contains(c))
        {
            return None;
        }
        self.prefix = format!("{}:", std::str::from_utf8(q).ok()?);
        self.row = format!("<{}row", self.prefix).into_bytes();
        self.close = format!("</{}sheetData>", self.prefix).into_bytes();
        Some(pos)
    }

    pub fn row_open(&self) -> &[u8] {
        if self.prefix.is_empty() {
            b"<row"
        } else {
            &self.row
        }
    }
    pub fn sheet_close(&self) -> &[u8] {
        if self.prefix.is_empty() {
            b"</sheetData>"
        } else {
            &self.close
        }
    }

    pub fn normalize(&mut self, raw: &[u8]) -> Option<()> {
        self.buf.clear();
        let mut reader = Reader::from_reader(raw);
        let mut inline = 0;
        loop {
            let event = reader.read_event().ok()?;
            if inline > 0 {
                match event {
                    Event::Start(_) => inline += 1,
                    Event::End(_) => inline -= 1,
                    Event::Eof => return None,
                    _ => (),
                }
                continue;
            }
            match event {
                Event::Start(ref e) | Event::Empty(ref e) => {
                    let empty = matches!(event, Event::Empty(_));
                    let name = e.local_name();
                    if name.as_ref() == b"is" {
                        self.buf.extend_from_slice(b"<is></is>");
                        inline = usize::from(!empty);
                        continue;
                    }
                    if !matches!(name.as_ref(), b"c" | b"row" | b"f" | b"v") {
                        return None;
                    }
                    self.buf.push(b'<');
                    self.buf.extend_from_slice(name.as_ref());
                    if matches!(name.as_ref(), b"row" | b"c") && !attribute(e, b"r", &mut self.buf)?
                    {
                        return None;
                    }
                    if name.as_ref() == b"c" {
                        attribute(e, b"s", &mut self.buf)?;
                    }
                    if matches!(name.as_ref(), b"c" | b"f") {
                        attribute(e, b"t", &mut self.buf)?;
                    }
                    if empty {
                        self.buf.push(b'/')
                    }
                    self.buf.push(b'>');
                }
                Event::End(e) => {
                    self.buf.extend_from_slice(b"</");
                    self.buf.extend_from_slice(e.local_name().as_ref());
                    self.buf.push(b'>');
                }
                Event::Text(t) => self.buf.extend_from_slice(&t),
                Event::CData(t) => {
                    let text = std::str::from_utf8(&t).ok()?;
                    self.buf
                        .extend_from_slice(quick_xml::escape::escape(text).as_bytes());
                }
                Event::Comment(_) => (),
                Event::Eof => break,
                _ => return None,
            }
            if self.buf.len() > super::LIMIT {
                return None;
            }
        }
        Some(())
    }
}

fn attribute(e: &BytesStart<'_>, key: &[u8], buf: &mut Vec<u8>) -> Option<bool> {
    let Some(a) = e.try_get_attribute(key).ok()? else {
        return Some(false);
    };
    if !a.value.iter().all(u8::is_ascii_alphanumeric) {
        return None;
    }
    buf.push(b' ');
    buf.extend_from_slice(key);
    buf.extend_from_slice(b"=\"");
    buf.extend_from_slice(&a.value);
    buf.push(b'"');
    Some(true)
}
