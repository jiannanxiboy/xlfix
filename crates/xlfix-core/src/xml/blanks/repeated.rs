//! A repeated row is only accepted after matching every byte, including
//! the incremented row index in every address. No gaps or inferred cells.
use super::*;

#[derive(Default)]
pub(super) struct Pattern {
    bytes: Vec<u8>,
    offsets: Vec<usize>,
    digits: usize,
}

impl Pattern {
    pub(super) fn capture(&mut self, raw: &[u8], row: &Row) {
        self.bytes.clear();
        self.offsets.clear();
        if !row.bare
            || !row.ordinary
            || row.cells.is_empty()
            || !raw.starts_with(b"<row r=\"")
            || raw.contains(&b'[')
        {
            return;
        }
        let number = row.number.to_string();
        if !raw[8..].starts_with(number.as_bytes()) || raw.get(8 + number.len()) != Some(&b'"') {
            return;
        }
        self.offsets.push(8);
        self.capture_cells(raw, &row.cells, 0, number.as_bytes());
    }

    pub(super) fn capture_tail(&mut self, raw: &[u8], row: &Row, first: usize) {
        self.bytes.clear();
        self.offsets.clear();
        self.capture_cells(
            raw,
            &row.cells[first..],
            row.cells[first].range.start,
            row.number.to_string().as_bytes(),
        );
    }

    fn capture_cells(&mut self, raw: &[u8], cells: &[input::Cell], start: usize, number: &[u8]) {
        for c in cells {
            let tag = &raw[c.range.clone()];
            if c.blank.is_none() || !tag.starts_with(b"<c r=\"") {
                return;
            }
            let letters = if c.col <= 26 {
                1
            } else if c.col <= 702 {
                2
            } else {
                3
            };
            let at = 6 + letters;
            if !tag.get(at..).is_some_and(|v| v.starts_with(number))
                || tag.get(at + number.len()) != Some(&b'"')
            {
                return;
            }
            self.offsets.push(c.range.start + at - start);
        }
        self.digits = number.len();
        self.bytes.extend_from_slice(&raw[start..]);
    }

    pub(super) fn tail_start(&mut self, raw: &[u8]) -> Option<usize> {
        let start = raw.len().checked_sub(self.bytes.len())?;
        (self.advance() && raw[start..] == self.bytes).then_some(start)
    }

    // Split the run at a change in digit width. All retained source ranges
    // therefore stay valid even when only the first row was parsed.
    pub(super) fn advance(&mut self) -> bool {
        if self.bytes.is_empty() {
            return false;
        }
        let at = self.offsets[0];
        let digits = &mut self.bytes[at..at + self.digits];
        let Some(k) = digits.iter().rposition(|&v| v != b'9') else {
            return false;
        };
        digits[k] += 1;
        digits[k + 1..].fill(b'0');
        let d = digits[k];
        for &offset in &self.offsets[1..] {
            self.bytes[offset + k] = d;
            if k + 1 < self.digits {
                self.bytes[offset + k + 1..offset + self.digits].fill(b'0');
            }
        }
        true
    }

    pub(super) fn matches_next(&mut self, raw: &[u8]) -> bool {
        raw.len() == self.bytes.len() && self.advance() && self.bytes == raw
    }
}

impl Layout {
    pub(super) fn tall(&self) -> bool {
        self.last.0 < self.min_run && self.last.1 >= self.min_run && self.last.1 < MAX_ROW
    }

    // observe() already saw the first row. No formula, nonblank, custom
    // row style, horizontal run or physical bottom can occur in this run.
    pub(super) fn finish_run(&mut self, row: &Row, last: usize, view: &mut Projection) {
        if last <= row.number {
            return;
        }
        for cell in &row.cells {
            let c = &mut self.columns[cell.col];
            c.explicit += last - row.number;
            c.tail.end = last;
            if c.last_match == row.number {
                c.last_match = last;
            }
        }
        view.repeat(row.number, last);
    }

    // Non-edge, bare, all-blank rows only. The renderer can change its
    // decision at the content floor, a protection boundary, the endpoints
    // of a vertical run, or the last row. The first occurrence of each
    // column has already been rendered with the template's first row.
    fn stable_until(&self, row: &Row, last: usize) -> usize {
        let r = row.number;
        if r == self.last.1 {
            return r;
        }
        let mut end = last.min(self.last.1 - 1);
        if r <= self.bottom_content {
            end = end.min(self.bottom_content);
        }
        for cell in &row.cells {
            let c = &self.columns[cell.col];
            if c.protected >= r {
                end = end.min(c.protected);
            }
            let i = c.runs.partition_point(|v| v.end < r);
            if let Some(run) = c.runs.get(i) {
                end = end.min(if run.start > r {
                    run.start - 1
                } else {
                    run.end
                });
            }
        }
        end
    }

    pub(super) fn repeat_rows(
        &self,
        raw: &[u8],
        row: &mut Row,
        last: usize,
        summary: &mut Summary,
        out: &mut Vec<u8>,
        emit: &mut impl FnMut(&[u8]) -> Result<()>,
    ) -> Result<()> {
        let mut pattern = Pattern::default();
        pattern.capture(raw, row);
        let mut rendered = Pattern::default();
        while row.number < last {
            ensure!(pattern.advance(), "invalid repeated row");
            row.number += 1;
            let end = self.stable_until(row, last);
            let before = summary.clone();
            self.render(&pattern.bytes, row, summary, out, false)?;
            if !out.is_empty() {
                emit(out)?;
                if row.number < end {
                    let mut kept = Row::default();
                    kept.parse(out, self.count, self.last.0)?;
                    rendered.capture(out, &kept);
                    if rendered.bytes.is_empty() {
                        continue;
                    }
                }
            }
            let extra = end - row.number;
            if extra == 0 {
                continue;
            }
            if !out.is_empty() {
                for _ in 0..extra {
                    ensure!(rendered.advance(), "invalid repeated output");
                    emit(&rendered.bytes)?;
                }
            }
            if summary.count() != before.count() {
                summary.last.1 = end;
            }
            summary.vertical += extra * (summary.vertical - before.vertical);
            summary.horizontal += extra * (summary.horizontal - before.horizontal);
            summary.lossless += extra * (summary.lossless - before.lossless);
            summary.inherited += extra * (summary.inherited - before.inherited);
            summary.saved += extra as i64 * (summary.saved - before.saved);
            row.number = end;
            // The next interval starts at a different boundary. Rebase
            // the input template without stepping through skipped rows.
            if end < last {
                let number = end.to_string();
                for &at in &pattern.offsets {
                    pattern.bytes[at..at + pattern.digits].copy_from_slice(number.as_bytes());
                }
            }
        }
        Ok(())
    }
}
