//! Streaming decision kernel. The XML adapter supplies strictly ordered cells.
use anyhow::{Result, ensure};

pub const MAX_COL: usize = 16_384;
pub const MAX_ROW: usize = 1_048_576;
pub type Point = (usize, usize); // (column, row), one-based

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Savings {
    pub cells: u64,
    pub bytes: u64,
}

impl Savings {
    fn add(&mut self, bytes: u64, n: usize) {
        self.cells += n as u64;
        self.bytes += bytes * n as u64;
    }
}

#[derive(Debug, PartialEq, Eq)]
pub struct Candidate {
    pub col: usize,
    pub old: usize,
    pub target: usize,
    pub savings: Savings,
}

#[derive(Default)]
struct Column {
    old: Option<usize>,
    protection_delta: i64,
    seen: bool,
    // Count of explicit plain blanks matching the first blank in this column.
    first_style: Option<usize>,
    matching: usize,
    // Invalidate suffix counters lazily, even on a very wide sparse sheet.
    epoch: usize,
    reuse: Savings,
    promote: Savings,
}

pub struct Sheet {
    cols: Vec<Column>,
    declared_first: Point,
    declared_last: Point,
    first: Point,
    last: Point,
    prev_row: usize,
    next_col: usize,
    pub start: usize,
}

pub struct Cell {
    pub col: usize,
    // None for values, formulas, metadata, implicit styles and non-empty tags.
    pub blank: Option<usize>,
    pub bytes: u64,
}

impl Sheet {
    pub fn new(first: Point, last: Point) -> Self {
        Self {
            cols: (0..=last.0 + 1).map(|_| Column::default()).collect(),
            declared_first: first,
            declared_last: last,
            first: (MAX_COL, MAX_ROW),
            last: (0, 0),
            prev_row: 0,
            next_col: 1,
            start: first.1 + 1,
        }
    }

    pub fn define(&mut self, lo: usize, hi: usize, old: Option<usize>) -> Result<()> {
        ensure!(
            self.next_col <= lo && lo <= hi && hi <= MAX_COL,
            "invalid col range"
        );
        self.next_col = hi + 1;
        for x in lo..=hi.min(self.declared_last.0) {
            self.cols[x].old = old;
        }
        Ok(())
    }

    pub fn protect(&mut self, lo: usize, hi: usize) {
        if lo <= self.declared_last.0 {
            self.cols[lo].protection_delta += 1;
            self.cols[hi.min(self.declared_last.0) + 1].protection_delta -= 1;
        }
    }

    pub fn row(&mut self, r: usize, ordinary: bool, cells: &[Cell]) -> Result<()> {
        self.rows(r, r, ordinary, cells)
    }

    // A run includes the parsed row and its byte-verified, equal-width copies.
    pub fn rows(&mut self, r: usize, end: usize, ordinary: bool, cells: &[Cell]) -> Result<()> {
        ensure!(
            r > self.prev_row && r <= end && end <= self.declared_last.1,
            "invalid row order"
        );
        self.prev_row = end;
        let plain = ordinary && cells.iter().all(|c| c.blank.is_some());
        ensure!(plain || end == r, "non-blank run");
        if !plain {
            self.start = self.start.max(r + 1);
        }
        let stop = (end + 1).min(self.declared_last.1);
        let mut prev = 0;
        for cell in cells {
            ensure!(
                prev < cell.col && cell.col <= self.declared_last.0,
                "invalid cell order"
            );
            let c = &mut self.cols[cell.col];
            // Preserve both axes even when the last row is narrower than the rest.
            let first_col = prev == 0;
            let from = self.start.max(r + usize::from(!c.seen));
            c.seen = true;
            prev = cell.col;
            self.first = (self.first.0.min(prev), self.first.1.min(r));
            self.last = (self.last.0.max(prev), end);
            let Some(xf) = cell.blank else { continue };
            if *c.first_style.get_or_insert(xf) == xf {
                c.matching += end - r + 1;
            }
            if first_col || from >= stop || c.old.is_none() {
                continue;
            }
            if c.epoch != self.start {
                c.epoch = self.start;
                c.reuse = Savings::default();
                c.promote = Savings::default();
            }
            if c.old == Some(xf) {
                c.reuse.add(cell.bytes, stop - from);
            } else {
                c.promote.add(cell.bytes, stop - from);
            }
        }
        Ok(())
    }

    pub fn finish(self) -> Result<Vec<Candidate>> {
        ensure!(
            self.first == self.declared_first && self.last == self.declared_last,
            "dimension mismatch"
        );
        let mut result = vec![];
        let mut protected = 0;
        for (col, c) in self.cols.into_iter().enumerate() {
            protected += c.protection_delta;
            if protected > 0 || c.epoch != self.start {
                continue;
            }
            let Some(old) = c.old else { continue };
            // Unique, ordered coordinates make matching == B a coverage proof.
            // Reusing a default requires no coverage proof for the other cells.
            let (target, savings) = if c.matching == self.last.1 && c.promote.cells > 0 {
                (c.first_style.unwrap(), c.promote)
            } else {
                (old, c.reuse)
            };
            if savings.cells > 0 {
                result.push(Candidate {
                    col,
                    old,
                    target,
                    savings,
                });
            }
        }
        Ok(result)
    }
}
