//! A template is learned from a parsed blank row, never from an address range.
use quick_xml::events::BytesStart;
use std::io::{self, BufRead};

#[derive(Default)]
pub(super) struct Template {
    line: Vec<u8>,
    slots: Vec<usize>,
    digits: String,
    start: u64,
}

impl Template {
    pub fn begin(&mut self, tag: &BytesStart, row: usize, ordinary: bool, offset: u64) {
        self.line.clear();
        self.slots.clear();
        if ordinary {
            self.digits = row.to_string();
            self.start = offset;
            self.push(tag, b">");
        }
    }

    pub fn cell(&mut self, tag: &BytesStart, blank: bool) {
        if !blank {
            self.line.clear();
        } else if !self.line.is_empty() {
            self.push(tag, b"/>");
        }
    }

    fn push(&mut self, tag: &BytesStart, close: &[u8]) {
        // Use only the parsed r attribute, even when s or spans contains the
        // very same digits. Reject encoded coordinates and unexpected offsets.
        let slot = || {
            let a = tag.try_get_attribute("r").ok()??;
            let digits = a.value.strip_suffix(self.digits.as_bytes())?;
            if !digits.iter().all(u8::is_ascii_uppercase) {
                return None;
            }
            let base = (a.value.as_ptr() as usize).checked_sub(tag.as_ptr() as usize)?;
            let pos = base.checked_add(digits.len())?;
            tag.get(pos..)?
                .starts_with(self.digits.as_bytes())
                .then_some(pos)
        };
        if self.line.len() + tag.len() > 1 << 20 {
            self.line.clear();
            return;
        }
        let Some(pos) = slot() else {
            self.line.clear();
            return;
        };
        self.line.push(b'<');
        self.slots
            .push(self.line.len() + pos + self.digits.len() - 1);
        self.line.extend_from_slice(tag);
        self.line.extend_from_slice(close);
    }

    pub fn extend(
        &mut self,
        mut input: impl BufRead,
        offset: u64,
        r: usize,
        bottom: usize,
    ) -> io::Result<usize> {
        if self.line.is_empty() || self.slots.len() < 2 {
            return Ok(r);
        }
        self.line.extend_from_slice(b"</row>");
        // Whitespace, comments, unusual delimiters etc. stay on the XML path.
        if offset - self.start != self.line.len() as u64 {
            return Ok(r);
        }
        let mut end = r;
        let limit = bottom.min(10usize.pow(self.digits.len() as u32) - 1);
        while end < limit {
            // Only the last digit changes on nine out of ten rows. A carry
            // is bounded by the digit width; a wider row is parsed afresh.
            let mut number = end + 1;
            let mut shift = 0;
            loop {
                let digit = b'0' + (number % 10) as u8;
                for &at in &self.slots {
                    self.line[at - shift] = digit;
                }
                if digit != b'0' {
                    break;
                }
                shift += 1;
                number /= 10;
            }
            if !input.fill_buf()?.starts_with(&self.line) {
                break;
            }
            input.consume(self.line.len());
            end += 1;
        }
        Ok(end)
    }
}
