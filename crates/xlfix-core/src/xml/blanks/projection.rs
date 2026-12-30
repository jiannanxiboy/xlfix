//! A bounded view for the three reference consumers. On wide sheets, retain
//! enough information to replay long runs through the ordinary renderer.
use super::*;
use input::Cell;

const LIMIT: usize = 8 << 20;

#[derive(Default)]
pub(in crate::xml) struct Sheets {
    pub(in crate::xml) clean: std::collections::HashSet<String>,
    data: HashMap<String, Projection>,
    used: usize,
}

impl Sheets {
    pub(super) fn start(size: u64) -> Projection {
        if size < LIMIT as u64 {
            return Projection::default();
        }
        Projection {
            limit: LIMIT,
            ..Projection::default()
        }
    }

    pub(super) fn save(&mut self, name: &str, view: Projection) {
        if view.limit != 0 && view.space() <= LIMIT - self.used {
            self.used += view.space();
            self.data.insert(name.to_owned(), view);
        }
    }

    pub(in crate::xml) fn get(&self, name: &str) -> Option<&[u8]> {
        self.data.get(name).map(|v| v.data.as_slice())
    }

    pub(super) fn replay(&self, name: &str) -> Option<&Projection> {
        let v = self.data.get(name)?;
        (!v.stripes.is_empty() || !v.repeats.is_empty()).then_some(v)
    }
}

#[derive(Default)]
pub(super) struct Projection {
    pub(super) data: Vec<u8>,
    limit: usize,
    pub(super) stripes: Vec<Stripe>,
    pub(super) repeats: Vec<(usize, usize)>,
}

#[derive(Clone, Copy)]
pub(super) struct Stripe {
    pub row: usize,
    first: usize,
    col: usize,
    count: usize,
    xf: usize,
    bytes: usize,
}

// A positive proof is reusable only for the same column range, XF and
// effective row style. Protected row bounds are monotone within one sheet.
#[derive(Default)]
pub(super) struct Discard {
    proven: Option<(usize, usize, usize, Option<usize>)>,
}

impl Stripe {
    pub(super) fn discard(
        &self,
        row: &Row,
        layout: &Layout,
        proof: &mut Discard,
        s: &mut Summary,
    ) -> bool {
        let end = self.col + self.count;
        // No promotions or vertical removals on a short, non-edge sheet.
        // Neither neighbour may lose a run it would otherwise belong to.
        if layout.last.0 == MAX_COL
            || layout.last.1 >= layout.min_run
            || self.col <= layout.right_content
            || self.col <= layout.first.0
            || self.count < layout.min_run
            || !layout.horizontal
            || !row.ordinary
            || self.first == 0
            || self.first >= row.cells.len()
        {
            return false;
        }
        let left = &row.cells[self.first - 1];
        let right = &row.cells[self.first];
        if (left.col + 1 == self.col
            && left.blank == Some(self.xf)
            && (left.col > layout.right_content || self.row > layout.bottom_content))
            || (right.col == end && right.col != layout.last.0 && right.blank == Some(self.xf))
        {
            return false;
        }
        let key = (self.col, end, self.xf, row.style);
        if proof.proven != Some(key) {
            if layout.columns[self.col..end].iter().any(|c| {
                c.referenced || c.protected >= self.row || c.inherited(row.style) == self.xf
            }) {
                return false;
            }
            proof.proven = Some(key);
        }
        s.horizontal += self.count;
        s.saved += self.bytes as i64;
        let first = s.first.get_or_insert((self.col, self.row));
        first.0 = first.0.min(self.col);
        s.last = (s.last.0.max(end - 1), self.row);
        true
    }

    // An empty range marks a virtual cell. If the renderer keeps even one,
    // the caller must discard the speculative output and read the source.
    pub(super) fn restore(&self, row: &mut Row, summary: &mut Summary) -> Result<usize> {
        let pos = row
            .cells
            .get(self.first)
            .context("missing stripe boundary")?
            .range
            .start;
        row.cells.splice(
            self.first..self.first,
            (self.col..self.col + self.count).map(|col| Cell {
                col,
                blank: Some(self.xf),
                style: Some(self.xf),
                range: pos..pos,
            }),
        );
        summary.saved += self.bytes as i64;
        Ok(self.count)
    }
}

// Once the full parser has proved a long ordinary tail, compare its
// literal bytes with only the row digits incremented. Parse the prefix and
// right witness normally. The first exception invalidates the prediction.
#[derive(Default)]
pub(super) struct Tail {
    pattern: repeated::Pattern,
    compact: Vec<u8>,
}

impl Tail {
    pub(super) fn learn(&mut self, raw: &[u8], row: &Row, layout: &Layout, view: &Projection) {
        if layout.horizontal
            && layout.last.1 < layout.min_run
            && layout.last.0 < MAX_COL
            && let Some(stripe) = view.stripes.last()
            && stripe.row == row.number
        {
            self.pattern.capture_tail(raw, row, stripe.first);
        }
    }

    pub(super) fn parse(
        &mut self,
        raw: &[u8],
        row: &mut Row,
        layout: &Layout,
        view: &mut Projection,
    ) -> bool {
        let Some(mut stripe) = view.stripes.last().copied() else {
            return false;
        };
        if stripe.row != row.number {
            return false;
        }
        let Some(start) = self.pattern.tail_start(raw) else {
            return false;
        };
        self.compact.clear();
        self.compact.extend_from_slice(&raw[..start]);
        self.compact.extend_from_slice(&raw[start + stripe.bytes..]);
        if row
            .parse(&self.compact, layout.count, layout.last.0)
            .is_err()
            || !row.ordinary
            || row.number != stripe.row + 1
            || row.cells.len() < 2
        {
            return false;
        }
        let i = row.cells.len() - 1;
        if row.cells[i].range.start != start
            || row.cells[i].col != stripe.col + stripe.count
            || row.cells[i - 1].col >= stripe.col
        {
            return false;
        }
        stripe.first = i;
        stripe.row = row.number;
        view.stripes.push(stripe);
        view.push(&self.compact);
        true
    }
}

impl Projection {
    pub(super) fn active(&self) -> bool {
        self.limit != 0
    }

    fn space(&self) -> usize {
        self.data.capacity()
            + self.repeats.capacity() * size_of::<(usize, usize)>()
            + self.stripes.capacity() * size_of::<Stripe>()
    }

    pub(super) fn repeat(&mut self, first: usize, last: usize) {
        if self.limit != 0 {
            self.repeats.push((first, last));
            if self.space() > self.limit {
                *self = Self::default();
            }
        }
    }

    pub(super) fn push(&mut self, bytes: &[u8]) {
        if self.limit == 0 {
            return;
        }
        if bytes.len() > self.limit - self.data.len() {
            *self = Self::default();
            return;
        }
        self.data.extend_from_slice(bytes);
        if self.space() > self.limit {
            *self = Self::default();
        }
    }

    pub(super) fn row(&mut self, raw: &[u8], row: &Row, layout: &Layout) {
        if self.limit == 0 {
            return;
        }
        if layout.tall() {
            // Keep the first row of each proven run and all exceptions.
            self.push(raw);
            return;
        }
        if layout.last.0 >= layout.min_run {
            // Keep the boundary cells and every byte outside the run. The
            // protected ranges and the final content boundary are not yet
            // known. Selection is a cache hint, never a deletion decision.
            let end = row.cells.len().saturating_sub(1);
            if row.ordinary
                && row.number > layout.first.1
                && end >= layout.min_run
                && let Some(xf) = row.cells[end - 1].blank
            {
                let mut first = end;
                while first > 1 {
                    let c = &row.cells[first - 1];
                    let next = &row.cells[first];
                    if c.blank != Some(xf)
                        || c.col <= layout.right_content
                        || c.col + 1 != next.col
                        || c.range.end != next.range.start
                    {
                        break;
                    }
                    first -= 1;
                }
                if end - first >= layout.min_run {
                    let a = &row.cells[first];
                    let b = &row.cells[end];
                    self.stripes.push(Stripe {
                        row: row.number,
                        first,
                        col: a.col,
                        count: end - first,
                        xf,
                        bytes: b.range.start - a.range.start,
                    });
                    self.push(&raw[..a.range.start]);
                    self.push(&raw[b.range.start..]);
                    return;
                }
            }
            self.push(raw);
            return;
        }
        // An eligible blank has only validated address and numeric XF
        // attributes. There is no text, formula or external [id] in it.
        // Retain all other XML, including the row attributes. Bare rows
        // with no content can also be skipped unless spans has a link.
        if row.bare
            && row.cells.iter().all(|c| c.blank.is_some())
            && !raw.contains(&b'[')
            && from_utf8(raw).is_ok()
        {
            return;
        }
        let mut start = 0;
        for cell in &row.cells {
            if cell.blank.is_some() {
                if start < cell.range.start {
                    self.push(&raw[start..cell.range.start]);
                }
                start = cell.range.end;
            }
        }
        self.push(&raw[start..]);
    }
}
