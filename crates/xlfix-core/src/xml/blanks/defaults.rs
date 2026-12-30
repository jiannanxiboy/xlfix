//! Rewrite only affected column intervals, row headers and simple blanks.
//! Coordinate gaps never count as repetitions. If a promoted default would
//! change an implicit position, pin that position to its previous XF.
use super::*;

enum Removal {
    Inherited,
    Edge,
    Discard,
}

impl Layout {
    fn changed(&self, x: usize) -> Option<usize> {
        let c = self.columns.get(x)?;
        c.target.filter(|&id| id != c.declared_style.unwrap_or(0))
    }

    fn insert_columns(&self, out: &mut Vec<u8>, mut x: usize, end: usize) -> Result<()> {
        while x <= end {
            if let Some(id) = self.changed(x) {
                let start = x;
                while x < end && self.changed(x + 1) == Some(id) {
                    x += 1;
                }
                let width = self.default_width.context("unknown default column width")?;
                write!(
                    out,
                    r#"<col min="{start}" max="{x}" width="{width}" style="{id}"/>"#
                )?;
            }
            x += 1;
        }
        Ok(())
    }

    pub(super) fn header(&self, head: &[u8], summary: &mut Summary) -> Result<Vec<u8>> {
        let width = self.last.0;
        summary.cols = (1..=width).filter(|&x| self.changed(x).is_some()).count();
        if summary.cols == 0 {
            return Ok(head.to_vec());
        }
        let xml = format!("{}</sheetData></worksheet>", from_utf8(head)?);
        let doc = Document::parse(&xml)?;
        let root = doc.root_element();
        let mut out = Vec::new();
        if let Some(cols) = root.children().find(|n| n.has_tag_name((NS, "cols"))) {
            let mut pos = 0;
            let mut next = 1;
            for col in cols.children().filter(|n| n.is_element()) {
                let (mut lo, hi) = (number(col, "min")?, number(col, "max")?);
                out.extend_from_slice(&head[pos..col.range().start]);
                self.insert_columns(&mut out, next, lo - 1)?;
                next = hi + 1;
                pos = col.range().end;
                if (lo..=hi).all(|x| self.changed(x).is_none()) {
                    out.extend_from_slice(&head[col.range()]);
                    continue;
                }
                while lo <= hi {
                    let changed = self.changed(lo);
                    let mut end = lo;
                    while end < hi && self.changed(end + 1) == changed {
                        end += 1;
                    }
                    let mut start = col.range().start;
                    if let Some(id) = changed
                        && col.attribute("style").is_none()
                    {
                        let at = start + "<col".len();
                        out.extend_from_slice(&head[start..at]);
                        write!(out, r#" style="{id}""#)?;
                        start = at;
                    }
                    for a in col.attributes().filter(|a| a.namespace().is_none()) {
                        let value = match a.name() {
                            "min" => lo,
                            "max" => end,
                            "style" if changed.is_some() => changed.unwrap(),
                            _ => continue,
                        };
                        let range = a.range_value();
                        out.extend_from_slice(&head[start..range.start]);
                        write!(out, "{value}")?;
                        start = range.end;
                    }
                    out.extend_from_slice(&head[start..col.range().end]);
                    lo = end + 1;
                }
            }
            let close = cols.range().end - "</cols>".len();
            ensure!(
                head[cols.range()].ends_with(b"</cols>"),
                "unsupported column group"
            );
            out.extend_from_slice(&head[pos..close]);
            self.insert_columns(&mut out, next, width)?;
            out.extend_from_slice(&head[close..]);
        } else {
            let at = root
                .children()
                .find(|n| n.has_tag_name((NS, "sheetData")))
                .context("missing sheetData")?
                .range()
                .start;
            out.extend_from_slice(&head[..at]);
            out.extend_from_slice(b"<cols>");
            self.insert_columns(&mut out, 1, width)?;
            out.extend_from_slice(b"</cols>");
            out.extend_from_slice(&head[at..]);
        }
        Ok(out)
    }

    fn row_tail(&self, row: &Row) -> Option<Run> {
        let cell = row.cells.last()?;
        if cell.col != MAX_COL {
            return None;
        }
        let xf = cell.blank?;
        let mut start = MAX_COL;
        for cell in row.cells.iter().rev().skip(1) {
            if cell.col + 1 != start || cell.blank != Some(xf) {
                break;
            }
            start = cell.col;
        }
        if row.number <= self.bottom_content {
            start = start.max(self.right_content + 1);
        }
        Some(Run {
            start,
            end: MAX_COL,
            xf,
        })
    }

    fn promote(&self, row: &Row, run: Run) -> bool {
        if run.start >= MAX_COL || !row.ordinary {
            return false;
        }
        // Already covered by the existing defaults. Avoid changing a row
        // (including its gaps) just because its suffix happens to reach XFD.
        if self.columns[run.start..=run.end]
            .iter()
            .all(|c| c.inherited(row.style) == run.xf)
        {
            return false;
        }
        // Do not extend the used rectangle to create compensation cells.
        if self.first.0 != 1 || (MAX_COL - row.cells.len()) >= run.len() - 1 {
            return false;
        }
        row.cells.iter().all(|cell| {
            cell.style.is_some()
                || (row.style.unwrap_or(0) == 0
                    && self.columns[cell.col].declared_style.unwrap_or(0) == 0)
        })
    }

    fn pin(
        &self,
        out: &mut Vec<u8>,
        s: &mut Summary,
        x: usize,
        r: usize,
        row: Option<usize>,
        change: Option<usize>,
    ) -> Result<()> {
        let col = &self.columns[x];
        let xf = col.inherited(row);
        if col.after(change.or(row)) == xf {
            return Ok(());
        }
        write!(out, r#"<c r="{}{r}" s="{xf}"/>"#, letters(x))?;
        s.pinned += 1;
        Ok(())
    }

    pub(super) fn gap(&self, r: usize, s: &mut Summary, out: &mut Vec<u8>) -> Result<()> {
        out.clear();
        write!(out, r#"<row r="{r}">"#)?;
        for &x in &self.compensate {
            self.pin(out, s, x, r, None, None)?;
        }
        out.extend_from_slice(b"</row>");
        s.saved -= out.len() as i64;
        Ok(())
    }

    // Edit spans and style in source order. Preserve height, hidden state,
    // grouping, descent and every other unaffected byte.
    fn row_header(
        raw: &[u8],
        row: &Row,
        change: Option<usize>,
        out: &mut Vec<u8>,
    ) -> Result<usize> {
        let mut start = 0;
        let style = row.style_value.as_ref().filter(|_| change.is_some());
        let mut edits = [
            row.spans.as_ref().map(|v| (v, None)),
            style.map(|v| (v, change)),
        ];
        edits.sort_by_key(|e| e.map(|(v, _)| v.start));
        for (range, value) in edits.into_iter().flatten() {
            out.extend_from_slice(&raw[start..range.start]);
            if let Some(id) = value {
                write!(out, "{id}")?;
            }
            start = range.end;
        }
        out.extend_from_slice(&raw[start..row.insert]);
        if let Some(id) = change
            && style.is_none()
        {
            write!(out, r#" s="{id}" customFormat="1""#)?;
        }
        Ok(row.insert)
    }

    pub(super) fn render(
        &self,
        raw: &[u8],
        row: &Row,
        s: &mut Summary,
        out: &mut Vec<u8>,
        discarded: bool,
    ) -> Result<usize> {
        out.clear();
        if !row.ordinary {
            out.extend_from_slice(raw);
            return Ok(0);
        }
        let r = row.number;
        let edge = self.row_tail(row);
        let promote = edge.filter(|&run| self.promote(row, run));
        let change = promote.map(|v| v.xf).filter(|&id| row.style != Some(id));
        let mut prev = 0;
        let mut start = if discarded {
            Self::row_header(raw, row, change, out)?
        } else {
            0
        };
        let mut removed = 0;
        let mut virtual_removed = 0;
        let pinned_before = s.pinned;
        let mut across_end = 0;
        let mut scan_next = 0;
        let mut pins = self.compensate.iter().copied().peekable();
        let fill_row = change.is_some() && row.cells.len() < MAX_COL;
        // The sentinel also covers absent trailing exceptions.
        for i in 0..=row.cells.len() {
            let cell = row.cells.get(i);
            let x = cell.map_or(self.last.0 + 1, |c| c.col);
            if (fill_row && prev + 1 < x) || pins.peek().is_some_and(|&v| v < x) {
                if start == 0 {
                    start = Self::row_header(raw, row, change, out)?;
                }
                let at = cell.map_or(raw.len() - b"</row>".len(), |c| c.range.start);
                out.extend_from_slice(&raw[start..at]);
                start = at;
                if fill_row {
                    for k in prev + 1..x {
                        self.pin(out, s, k, r, row.style, change)?;
                    }
                }
                while let Some(k) = pins.next_if(|&v| v < x) {
                    if !fill_row {
                        self.pin(out, s, k, r, row.style, change)?;
                    }
                }
            }
            let Some(cell) = cell else { break };
            pins.next_if(|&v| v == x);
            prev = x;
            let col = &self.columns[x];
            let after = col.after(change.or(row.style));
            if cell.style.is_none() && after != 0 && (change.is_some() || self.changed(x).is_some())
            {
                if start == 0 {
                    start = Self::row_header(raw, row, change, out)?;
                }
                let at = cell.range.start + 2;
                out.extend_from_slice(&raw[start..at]);
                out.extend_from_slice(br#" s="0""#);
                start = at;
                s.pinned += 1;
            }
            let Some(xf) = cell.blank else { continue };
            if x <= self.right_content && r <= self.bottom_content {
                continue;
            }
            // Measure the original run before removing any individual matches
            // or retaining witnesses. Only the lossy branch uses its length.
            if self.horizontal && edge.is_none() && i >= scan_next {
                let mut end = i + 1;
                while end < row.cells.len()
                    && row.cells[end].col == x + end - i
                    && row.cells[end].blank == Some(xf)
                {
                    end += 1;
                }
                scan_next = end;
                across_end = if end - i >= self.min_run { end } else { 0 };
            }
            // Keep witnesses for the four sides even if a sparse sheet
            // has no actual cells at its nominal corner coordinates.
            if ((r == self.first.1 && i == 0) || (r == self.last.1 && i + 1 == row.cells.len()))
                || (r == col.first && (x == self.first.0 || x == self.last.0))
                || x == MAX_COL
                || r == MAX_ROW
            {
                continue;
            }
            let col_edge = col.tail.end == MAX_ROW;
            if edge.is_some() && col_edge {
                continue;
            }
            let protected = col.referenced || col.protected >= r;
            // A different promotion on this sheet may have invalidated an
            // otherwise exact match. Always compare against the output XF.
            let (horizontal, kind) = if !protected && xf == after && xf == col.inherited(row.style)
            {
                let by_row =
                    row.style.is_some() || (col.declared_style.is_none() && x > self.right_content);
                (by_row, Removal::Inherited)
            } else if xf == after && promote.is_some_and(|run| !protected || x >= run.start) {
                // A new default can cover disjoint blanks before its tail.
                // Fold those now, otherwise the next pass would find them.
                (true, Removal::Edge)
            } else if col.target == Some(xf)
                && row.style.is_none()
                && (!protected || r >= col.tail.start)
            {
                (false, Removal::Edge)
            } else if protected || edge.is_some() || col_edge {
                // An edge exception must never fall back to lossy cleanup.
                continue;
            } else if i < across_end && x != self.first.0 && x != self.last.0 {
                (true, Removal::Discard)
            } else if r != self.first.1 && r != self.last.1 && col.vertical(r) {
                (false, Removal::Discard)
            } else {
                continue;
            };
            if start == 0 {
                start = Self::row_header(raw, row, change, out)?;
            }
            out.extend_from_slice(&raw[start..cell.range.start]);
            start = cell.range.end;
            removed += 1;
            virtual_removed += usize::from(cell.range.is_empty());
            s.record(x, r, horizontal, kind);
        }
        if change.is_some() && start != 0 {
            s.rows += 1;
        }
        if removed > 0
            && removed == row.cells.len()
            && row.bare
            && change.is_none()
            && s.pinned == pinned_before
        {
            out.clear();
        } else {
            out.extend_from_slice(&raw[start..]);
        }
        s.saved += raw.len() as i64 - out.len() as i64;
        Ok(virtual_removed)
    }
}

impl Summary {
    fn record(&mut self, x: usize, r: usize, horizontal: bool, kind: Removal) {
        if horizontal {
            self.horizontal += 1;
        } else {
            self.vertical += 1;
        }
        self.lossless += usize::from(!matches!(kind, Removal::Discard));
        self.inherited += usize::from(matches!(kind, Removal::Inherited));
        let first = self.first.get_or_insert((x, r));
        first.0 = first.0.min(x);
        self.last = (self.last.0.max(x), r);
    }
}
