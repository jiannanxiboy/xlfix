//! Negative evidence only. Observe the ORIGINAL bytes before tail removes cells.
use memchr::memmem;
use quick_xml::{Reader, events::Event};
use std::io::{self, Read};

const WINDOW: u64 = 2 << 20;

pub(super) enum Header {
    NoEligibleColumn,
    CheckEdge(Edge),
}

// Only a complete header can exclude a sheet. XML events distinguish real
// elements from comments, and a split tag or an ambiguity means "scan".
pub(super) fn header(prefix: &[u8]) -> Option<Header> {
    let mut reader = Reader::from_reader(prefix);
    let mut depth = 0usize;
    let mut dimension = None;
    let mut eligible = false;
    loop {
        let event = reader.read_event().ok()?;
        let empty = matches!(event, Event::Empty(_));
        match event {
            Event::Start(e) | Event::Empty(e) => {
                match (depth, e.name().as_ref()) {
                    (0, b"worksheet") if !empty && super::attr(&e, "xmlns").ok()? == super::NS => {}
                    (0, _) => return None,
                    (1, b"dimension") if dimension.is_none() => {
                        dimension = Some(super::bounds(&super::attr(&e, "ref").ok()?).ok()?);
                    }
                    (2, b"col") => {
                        let ((left, _), (right, _)) = dimension?;
                        let lo = super::attr(&e, "min").ok()?.parse::<usize>().ok()?;
                        let hi = super::attr(&e, "max").ok()?.parse::<usize>().ok()?;
                        if lo == 0 || lo > hi || hi > super::MAX_COL {
                            return None;
                        }
                        // The leftmost column is always a row anchor. Style 0
                        // is explicit and must be treated like any other XF.
                        eligible |= lo <= right
                            && hi > left
                            && e.try_get_attribute("style").ok()?.is_some();
                    }
                    (1, b"sheetData") if !empty => {
                        let (_, (right, _)) = dimension?;
                        return Some(if eligible {
                            Header::CheckEdge(Edge {
                                skip: reader.buffer_position(),
                                letters: super::letters(right),
                                previous: [0; 2],
                            })
                        } else {
                            Header::NoEligibleColumn
                        });
                    }
                    (_, b"dimension" | b"col" | b"sheetData" | b"worksheet") => return None,
                    _ => {}
                }
                depth += usize::from(!empty);
            }
            Event::End(_) => depth = depth.checked_sub(1)?,
            Event::Eof | Event::DocType(_) | Event::CData(_) => return None,
            _ => {}
        }
    }
}

// The full validator requires a literal A1 coordinate in the rightmost
// declared column. Its letters must occur after the opening sheetData tag.
// A hit (even in unrelated text) only disables this negative proof.
pub(super) struct Edge {
    skip: u64,
    letters: String,
    previous: [u8; 2],
}

impl Edge {
    fn seen(&mut self, data: &[u8]) -> bool {
        let skip = self.skip.min(data.len() as u64);
        self.skip -= skip;
        let data = &data[skip as usize..];
        let token = self.letters.as_bytes();
        // Excel column names have at most three letters.
        for i in 1..token.len() {
            if self.previous.ends_with(&token[..i]) && data.starts_with(&token[i..]) {
                return true;
            }
        }
        match data {
            [] => return false,
            [one] => self.previous = [self.previous[1], *one],
            [.., a, b] => self.previous = [*a, *b],
        }
        memmem::find(data, token).is_some()
    }
}

pub struct Probe<R> {
    src: R,
    left: u64,
    suffix: Vec<u8>,
    eof: bool,
    pub(super) missing_edge: Option<Edge>,
}

impl<R: Read> Probe<R> {
    pub fn new(src: R, size: u64) -> Self {
        Self {
            src,
            left: size,
            suffix: Vec::new(),
            eof: false,
            missing_edge: None,
        }
    }

    pub fn complete(&self) -> bool {
        self.eof && self.left == 0
    }

    pub fn rules_out(&self) -> bool {
        if !self.complete() {
            return false;
        }
        // A paired cell resets the suffix. With at most one later row,
        // only the retained final row can follow it, even across row gaps.
        let Some(last) = memmem::rfind(&self.suffix, b"</c>") else {
            return false;
        };
        let rest = &self.suffix[last..];
        memmem::find(rest, b"</row></sheetData>").is_some()
            && memmem::find_iter(rest, b"<row").nth(1).is_none()
            && [b"-->", b"?>".as_slice(), b"]]>"]
                .iter()
                .all(|needle| memmem::find(rest, needle).is_none())
    }
}

impl<R: Read> Read for Probe<R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let n = self.src.read(buf)?;
        self.left = self.left.checked_sub(n as u64).ok_or_else(|| {
            io::Error::new(io::ErrorKind::InvalidData, "worksheet longer than declared")
        })?;
        self.eof = n == 0 && !buf.is_empty();
        if self
            .missing_edge
            .as_mut()
            .is_some_and(|edge| edge.seen(&buf[..n]))
        {
            self.missing_edge = None;
        }
        if self.left < WINDOW && n > 0 {
            let start = n.saturating_sub((WINDOW - self.left) as usize);
            self.suffix.extend_from_slice(&buf[start..n]);
        }
        Ok(n)
    }
}
