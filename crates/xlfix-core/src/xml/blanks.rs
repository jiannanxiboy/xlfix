//! Outside the content rectangle, a single blank may inherit its existing XF.
//! Only discarding a different XF requires a run longer than 10,000.
mod defaults;
mod input;
mod parallel;
mod projection;
mod references;
mod repeated;
use super::*;
use anyhow::{Context, bail};
pub(super) use input::letters;
use input::{Input, Row, bounds, xf};
use projection::Projection;
pub(super) use projection::Sheets;
use roxmltree::{Document, Node};
use std::io::BufReader;
use std::str::from_utf8;

const NS: &str = "http://schemas.openxmlformats.org/spreadsheetml/2006/main";
const REL: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
const MAX_COL: usize = 16384;
const MAX_ROW: usize = 1048576;
type Point = (usize, usize);
const MIN_DISCARD_RUN: usize = 10_001;

#[derive(Default, Clone, Copy)]
struct Run {
    start: usize,
    end: usize,
    xf: usize,
}

impl Run {
    fn len(self) -> usize {
        if self.end == 0 {
            0
        } else {
            self.end - self.start + 1
        }
    }

    fn extend(&mut self, pos: usize, xf: usize) -> Option<Self> {
        if self.end != 0 && self.end + 1 == pos && self.xf == xf {
            self.end = pos;
            None
        } else {
            Some(std::mem::replace(
                self,
                Self {
                    start: pos,
                    end: pos,
                    xf,
                },
            ))
        }
    }
}

#[derive(Default, Clone)]
struct Column {
    defined: bool,
    declared_style: Option<usize>,
    protected: usize,
    filter: Option<(usize, usize)>,
    referenced: bool,
    first: usize,
    explicit: usize,
    ambiguous: bool,
    last_match: usize,
    tail: Run,
    runs: Vec<Run>,
    target: Option<usize>,
}

impl Column {
    // An explicit row format wins over the column, even when it is XF 0.
    fn inherited(&self, row: Option<usize>) -> usize {
        row.or(self.declared_style).unwrap_or(0)
    }

    fn after(&self, row: Option<usize>) -> usize {
        row.or(self.target).or(self.declared_style).unwrap_or(0)
    }

    fn vertical(&self, r: usize) -> bool {
        let i = self.runs.partition_point(|v| v.end < r);
        self.runs.get(i).is_some_and(|v| v.start <= r)
    }
}

struct Layout {
    first: Point,
    last: Point,
    count: usize,
    columns: Vec<Column>,
    min_run: usize,
    right_content: usize,
    bottom_content: usize,
    horizontal: bool,
    uncertain_rows: bool,
    compensate: Vec<usize>,
    default_width: Option<f64>,
    protection_work: usize,
}

fn number(n: Node, key: &str) -> Result<usize> {
    Ok(n.attribute(key).context("missing index")?.parse()?)
}

impl Layout {
    // If actual content reaches both axes of the declared rectangle there is
    // no periphery. On narrow sheets even a provisional horizontal candidate
    // is impossible. The witnesses need not be in the same cell. The normal
    // parser must accept both rows; any doubt falls back to full discovery.
    fn covered(mut input: Input<impl Read>, count: usize) -> Result<bool> {
        let head = input.header()?;
        let layout = Self::new(&head, count, MIN_DISCARD_RUN)?;
        let (right, bottom) = layout.last;
        if right >= MIN_DISCARD_RUN {
            return Ok(false);
        }
        let mut row = Row::default();
        for _ in 0..8 {
            row.parse(input.row()?, count, right)?;
            if row
                .cells
                .last()
                .is_some_and(|c| c.col == right && c.blank.is_none())
            {
                if row.number == bottom {
                    input.footer()?;
                    return Ok(true);
                }
                // Use exactly the same row boundaries as discover. An unknown
                // spelling of the last row must not hide a single trailing XF.
                let key = format!(r#"<row r="{bottom}""#);
                loop {
                    let raw = input.row()?;
                    if !raw.starts_with(b"<row ") {
                        return Ok(false);
                    }
                    if raw.starts_with(key.as_bytes()) {
                        row.parse(raw, count, right)?;
                        input.footer()?;
                        return Ok(
                            row.number == bottom && row.cells.iter().any(|c| c.blank.is_none())
                        );
                    }
                }
            }
            if row.number >= bottom {
                return Ok(false);
            }
        }
        Ok(false)
    }

    fn new(head: &[u8], count: usize, min_run: usize) -> Result<Self> {
        let xml = format!("{}</sheetData></worksheet>", from_utf8(head)?);
        let doc = Document::parse(&xml)?;
        let root = doc.root_element();
        ensure!(
            root.has_tag_name((NS, "worksheet")),
            "unsupported worksheet"
        );
        let dim = root
            .children()
            .find(|n| n.has_tag_name((NS, "dimension")))
            .context("missing dimension")?;
        let (first, last) = bounds(dim.attribute("ref").context("missing ref")?)?;
        let mut columns = vec![Column::default(); last.0 + 1];
        let mut next = 1;
        let mut default_width = None;
        let mut seen = false;
        for n in root.children().filter(|n| n.is_element()) {
            ensure!(n.tag_name().namespace() == Some(NS), "unknown namespace");
            match n.tag_name().name() {
                "dimension" => ensure!(n == dim, "duplicate dimension"),
                "sheetPr" | "sheetViews" => {}
                "sheetFormatPr" => {
                    default_width = n
                        .attribute("defaultColWidth")
                        .and_then(|v| v.parse::<f64>().ok())
                        .filter(|&v| v > 0.0 && v <= 255.0);
                }
                "sheetData" => ensure!(
                    n.range().end > head.len() && n.attributes().len() == 0,
                    "bad sheetData"
                ),
                "cols" => {
                    ensure!(
                        !seen && head[n.range()].ends_with(b"</cols>"),
                        "invalid cols"
                    );
                    seen = true;
                    for col in n.children().filter(|n| n.is_element()) {
                        ensure!(
                            col.has_tag_name((NS, "col")) && !col.has_children(),
                            "bad col"
                        );
                        let (lo, hi) = (number(col, "min")?, number(col, "max")?);
                        ensure!(lo >= next && lo <= hi && hi <= MAX_COL, "bad column range");
                        next = hi + 1;
                        let old = col.attribute("style").map(|s| xf(s, count)).transpose()?;
                        for item in columns.iter_mut().take(hi + 1).skip(lo) {
                            item.defined = true;
                            item.declared_style = old;
                        }
                    }
                }
                _ => bail!("unsupported header element"),
            }
        }
        ensure!(
            root.descendants().all(|n| !n.is_element()
                || (n.tag_name().namespace() == Some(NS) && n.tag_name().name() != "extLst")),
            "unknown extension"
        );
        Ok(Self {
            first,
            last,
            count,
            columns,
            min_run,
            right_content: 0,
            bottom_content: 0,
            horizontal: false,
            uncertain_rows: false,
            compensate: Vec::new(),
            default_width,
            protection_work: 0,
        })
    }

    fn observe(&mut self, row: &Row) {
        let r = row.number;
        self.uncertain_rows |= !row.ordinary;
        // Once a horizontal candidate exists we no longer need last_match
        // to select this sheet. A short sheet cannot have a vertical run
        // or promote a column. Only boundary witnesses and content remain.
        if self.horizontal && self.last.1 < self.min_run && self.last.1 < MAX_ROW {
            if let Some(cell) = row.cells.iter().rev().find(|c| c.blank.is_none()) {
                self.right_content = self.right_content.max(cell.col);
                self.bottom_content = r;
            }
            for cell in [row.cells.first(), row.cells.last()].into_iter().flatten() {
                let c = &mut self.columns[cell.col];
                if c.first == 0 {
                    c.first = r;
                }
            }
            return;
        }
        let mut across = Run::default();
        for cell in &row.cells {
            let c = &mut self.columns[cell.col];
            if c.first == 0 {
                c.first = r;
            }
            c.explicit += usize::from(cell.style.is_some());
            c.ambiguous |= cell.style.is_none()
                && (row.style.unwrap_or(0) != 0 || c.declared_style.unwrap_or(0) != 0);
            if let Some(xf) = cell.blank {
                if row.ordinary && xf == c.inherited(row.style) {
                    c.last_match = r;
                }
                if let Some(run) = c.tail.extend(r, xf)
                    && run.len() >= self.min_run
                {
                    c.runs.push(run);
                }
                across.extend(cell.col, xf);
                self.horizontal |=
                    across.len() >= self.min_run || (cell.col == MAX_COL && across.len() > 1);
            } else {
                self.right_content = self.right_content.max(cell.col);
                self.bottom_content = r;
            }
        }
    }

    fn protect(&mut self, refs: &str, filter: bool) -> Result<()> {
        ensure!(!refs.trim().is_empty(), "missing reference");
        for range in refs.split_ascii_whitespace() {
            let ((lo, top), (hi, end)) = bounds(range)?;
            self.protection_work += hi - lo + 1;
            ensure!(
                self.protection_work <= 4_000_000,
                "too many protected ranges"
            );
            for x in lo..=hi.min(self.last.0) {
                let c = &mut self.columns[x];
                c.protected = c.protected.max(if filter { top } else { end });
                if filter {
                    ensure!(c.filter.replace((top, end)).is_none(), "ambiguous filters");
                }
            }
        }
        Ok(())
    }

    fn finish(
        &mut self,
        head: &[u8],
        footer: &[u8],
        notes: &[String],
        drawing: Option<&str>,
    ) -> Result<()> {
        let xml = format!("{}{}", from_utf8(head)?, from_utf8(footer)?);
        let doc = Document::parse(&xml)?;
        let root = doc.root_element();
        let data = root
            .children()
            .find(|n| n.has_tag_name((NS, "sheetData")))
            .context("missing data")?;
        ensure!(
            data.children()
                .all(|n| n.is_text() && n.text().is_some_and(|v| v.trim().is_empty())),
            "unexpected trailing row"
        );
        for n in data
            .next_siblings()
            .skip(1)
            .flat_map(|n| n.descendants())
            .filter(|n| n.is_element())
        {
            ensure!(
                n.tag_name().namespace() == Some(NS),
                "unknown worksheet extension"
            );
            let reference = || n.attribute("ref").context("missing ref");
            match n.tag_name().name() {
                "autoFilter" => {
                    let rf = reference()?;
                    self.protect(rf, true)?;
                    let ((lo, _), (hi, end)) = bounds(rf)?;
                    for field in n
                        .children()
                        .filter(|c| c.has_tag_name((NS, "filterColumn")))
                    {
                        let x = lo
                            .checked_add(number(field, "colId")?)
                            .context("bad filter column")?;
                        ensure!(x <= hi, "invalid filter column");
                        if x <= self.last.0 {
                            self.columns[x].protected = self.columns[x].protected.max(end);
                        }
                    }
                }
                "sortCondition" | "sortState" | "hyperlink" | "mergeCell" => {
                    self.protect(reference()?, false)?
                }
                "conditionalFormatting" | "dataValidation" => {
                    self.protect(n.attribute("sqref").context("missing sqref")?, false)?
                }
                "legacyDrawing" => ensure!(
                    drawing.is_some() && n.attribute((REL, "id")) == drawing,
                    "unknown drawing"
                ),
                "mergeCells" | "hyperlinks" | "dataValidations" | "filterColumn" | "filters"
                | "filter" | "customFilters" | "customFilter" | "cfRule" | "formula"
                | "formula1" | "formula2" | "phoneticPr" | "pageMargins" | "pageSetup"
                | "printOptions" | "headerFooter" | "oddHeader" | "evenHeader" | "oddFooter"
                | "evenFooter" => {}
                _ => bail!("unsupported worksheet feature"),
            }
        }
        for rf in notes {
            self.protect(rf, false)?;
        }

        Ok(())
    }

    fn classify(&mut self) {
        for (x, c) in self.columns.iter_mut().enumerate().skip(1) {
            let floor = if x > self.right_content {
                1
            } else {
                self.bottom_content + 1
            };
            let mut last = c.tail;
            if last.end == MAX_ROW {
                // Even if promotion fails, never fall back to lossy cleanup
                // anywhere in this column.
                c.runs.clear();
                last.start = last.start.max(floor);
                if last.start > last.end {
                    continue;
                }
                let old = c.declared_style.unwrap_or(0);
                // There is no benefit in materializing at least as many
                // exceptions as deletions. Exact byte savings are measured
                // separately after the column intervals have been split.
                let missing = MAX_ROW - c.explicit;
                if old == last.xf
                    // Excel hides a newly created col with no width. Do
                    // not guess a font-dependent implicit sheet width.
                    || ((c.defined || self.default_width.is_some()) && self.first.1 == 1
                        && (missing == 0 || !self.uncertain_rows)
                        && !c.ambiguous
                        && missing < last.len().saturating_sub(1))
                {
                    c.target = Some(last.xf);
                    c.tail = last;
                    if old != last.xf && missing != 0 {
                        self.compensate.push(x);
                    }
                }
            } else {
                if last.len() >= self.min_run {
                    c.runs.push(last);
                }
                c.runs.retain_mut(|v| {
                    v.start = v.start.max(floor);
                    v.start <= v.end && v.len() >= self.min_run
                });
            }
        }
    }

    fn candidate(&self) -> bool {
        self.horizontal
            || self.columns.iter().enumerate().any(|(x, c)| {
                c.target.is_some()
                    || !c.runs.is_empty()
                    || (c.last_match > c.protected
                        && !c.referenced
                        && (x > self.right_content || c.last_match > self.bottom_content))
            })
    }

    #[cfg(test)]
    fn discover(
        input: Input<impl Read>,
        count: usize,
        notes: &[String],
        drawing: Option<&str>,
        min_run: usize,
    ) -> Result<Self> {
        Self::collect(
            input,
            count,
            notes,
            drawing,
            min_run,
            &mut Projection::default(),
        )
    }

    fn collect(
        mut input: Input<impl Read>,
        count: usize,
        notes: &[String],
        drawing: Option<&str>,
        min_run: usize,
        projection: &mut Projection,
    ) -> Result<Self> {
        let head = input.header()?;
        let mut layout = Self::new(&head, count, min_run)?;
        projection.push(&head);
        // Even a small sheet can contain a single redundant style.
        let mut row = Row::default();
        let mut pattern = repeated::Pattern::default();
        let mut tail = projection::Tail::default();
        let mut previous = 0;
        let mut first = (MAX_COL, MAX_ROW);
        let mut last = (0, 0);
        while previous < layout.last.1 {
            let raw = input.row()?;
            if layout.tall() && pattern.matches_next(raw) {
                previous += 1;
                last.1 = previous;
                continue;
            }
            layout.finish_run(&row, previous, projection);
            let compact = tail.parse(raw, &mut row, &layout, projection);
            if !compact {
                row.parse(raw, count, layout.last.0)?;
            }
            ensure!(
                row.number > previous && row.number <= layout.last.1,
                "invalid row order"
            );
            previous = row.number;
            if let (Some(a), Some(b)) = (row.cells.first(), row.cells.last()) {
                first = (first.0.min(a.col), first.1.min(row.number));
                last = (last.0.max(b.col), row.number);
            }
            for rf in &row.formulas {
                layout.protect(rf, false)?;
            }
            layout.observe(&row);
            if !compact {
                projection.row(raw, &row, &layout);
                tail.learn(raw, &row, &layout, projection);
            }
            if layout.tall() && projection.active() {
                pattern.capture(raw, &row);
            }
        }
        layout.finish_run(&row, previous, projection);
        // Formatted columns can extend the declared right edge beyond the
        // last explicit cell. Never infer cells from that padding.
        ensure!(
            first == layout.first
                && last.1 == layout.last.1
                && (last.0 + 1..=layout.last.0).all(|x| layout.columns[x].declared_style.is_some()),
            "dimension mismatch"
        );
        let footer = input.footer()?;
        layout.finish(&head, &footer, notes, drawing)?;
        projection.push(&footer);
        layout.classify();
        Ok(layout)
    }

    fn rewrite(
        &self,
        input: Input<impl Read>,
        emit: impl FnMut(&[u8]) -> Result<()>,
    ) -> Result<Summary> {
        self.replay(input, &Projection::default(), emit)?
            .context("incomplete worksheet rewrite")
    }

    fn replay(
        &self,
        mut input: Input<impl Read>,
        view: &Projection,
        mut emit: impl FnMut(&[u8]) -> Result<()>,
    ) -> Result<Option<Summary>> {
        let head = input.header()?;
        let mut summary = Summary::default();
        let updated = self.header(&head, &mut summary)?;
        summary.saved = head.len() as i64 - updated.len() as i64;
        emit(&updated)?;
        let mut row = Row::default();
        let mut output = vec![];
        let mut proof = projection::Discard::default();
        let mut stripes = view.stripes.as_slice();
        let mut repeats = view.repeats.as_slice();
        while row.number < self.last.1 {
            let prev = row.number;
            let raw = input.row()?;
            row.parse(raw, self.count, self.last.0)?;
            if !self.compensate.is_empty() {
                for r in prev + 1..row.number {
                    self.gap(r, &mut summary, &mut output)?;
                    emit(&output)?;
                }
            }
            let mut discarded = false;
            let restored = if let Some(stripe) = stripes.first()
                && stripe.row == row.number
            {
                stripes = &stripes[1..];
                discarded = stripe.discard(&row, self, &mut proof, &mut summary);
                if discarded {
                    0
                } else {
                    stripe.restore(&mut row, &mut summary)?
                }
            } else {
                0
            };
            if self.render(raw, &row, &mut summary, &mut output, discarded)? != restored {
                return Ok(None);
            }
            emit(&output)?;
            if let Some(&(first, last)) = repeats.first()
                && first == row.number
            {
                self.repeat_rows(raw, &mut row, last, &mut summary, &mut output, &mut emit)?;
                repeats = &repeats[1..];
            }
        }
        emit(&input.footer()?)?;
        Ok((stripes.is_empty() && repeats.is_empty()).then_some(summary))
    }
}

#[derive(Default, Clone, Debug, PartialEq, Eq)]
struct Summary {
    horizontal: usize,
    vertical: usize,
    saved: i64,
    lossless: usize,
    inherited: usize,
    rows: usize,
    cols: usize,
    pinned: usize,
    first: Option<Point>,
    last: Point,
}
impl Summary {
    fn count(&self) -> usize {
        self.horizontal + self.vertical
    }
    fn range(&self) -> String {
        let (x, y) = self.first.unwrap();
        format!(
            "{}{}:{}{}",
            letters(x),
            y,
            letters(self.last.0),
            self.last.1
        )
    }
    fn effect(&self) -> String {
        let mut text = format!(
            "{} 内压缩空白样式（横向 {} 格，纵向 {} 格）",
            self.range(),
            self.horizontal,
            self.vertical
        );
        if self.inherited > 0 {
            text += &format!("。{} 格与原默认样式一致，直接无损省略", self.inherited);
        }
        if self.lossless > self.inherited || self.rows > 0 || self.cols > 0 {
            text += &format!(
                "。借助延伸到物理边界的样式无损省略 {} 格，调整 {} 行、{} 列默认值，显式保留 {} 个例外",
                self.lossless - self.inherited,
                self.rows,
                self.cols,
                self.pinned
            );
        }
        if self.count() > self.lossless {
            text += &format!(
                "。未到边界的 {} 格连续重复超过 10,000，清理后继承原默认格式",
                self.count() - self.lossless
            );
        }
        text
    }
}

pub(super) struct Patch {
    layout: Layout,
    summary: Summary,
    pub(super) cached: Option<writer::Encoded>,
}

impl Patch {
    pub(super) fn display(&self) -> (String, usize) {
        (
            self.summary.range(),
            self.summary.count() - self.summary.lossless,
        )
    }

    pub(super) fn write(
        &self,
        src: &mut impl Read,
        size: u64,
        out: &mut impl Write,
        name: &str,
        s: &Sink,
    ) -> Result<()> {
        let input = Input::new(src, size, name, s, "blank-write");
        let summary = self.layout.rewrite(input, |v| Ok(out.write_all(v)?))?;
        ensure!(summary == self.summary, "blank style patch changed");
        Ok(())
    }
}

struct Sheet {
    index: usize,
    name: String,
    size: u64,
    notes: Vec<String>,
    drawing: Option<String>,
}

const LARGE: u64 = 8 << 20;

fn discover_sheet(
    z: &mut Archive,
    sheet: &Sheet,
    probe: &mut open::Probe,
    count: usize,
    s: &Sink,
) -> Result<Option<(Layout, Projection)>> {
    let Sheet {
        index: i,
        name,
        size,
        notes,
        drawing,
    } = sheet;
    let (i, size) = (*i, *size);
    let progress = std::cell::Cell::new(0);
    let forward = |e: &Event| {
        if e.completed > progress.get() {
            progress.set(e.completed);
            s(e);
        }
    };
    if size >= LARGE {
        let input = Input::new(
            probe.wrap(z.by_index(i)?),
            size,
            name,
            &forward,
            "blank-scan",
        );
        if Layout::covered(input, count).unwrap_or(false) {
            emit(&forward, "blank-scan", name, size, size, "bytes");
            return Ok(None);
        }
    }
    *probe = open::Probe::default();
    let source = Input::new(
        probe.wrap(z.by_index(i)?),
        size,
        name,
        &forward,
        "blank-scan",
    );
    let mut projection = Sheets::start(size);
    match Layout::collect(
        source,
        count,
        notes,
        drawing.as_deref(),
        MIN_DISCARD_RUN,
        &mut projection,
    ) {
        Ok(layout) if layout.candidate() => Ok(Some((layout, projection))),
        Err(e) if e.is::<std::io::Error>() => Err(e),
        _ => Ok(None),
    }
}

pub(super) fn inspect(
    z: &mut Archive<'_>,
    workbook: &str,
    d: &mut Diagnosis,
    s: &Sink,
    runtime: crate::platform::Runtime,
    prepare: bool,
    views: &mut Sheets,
) -> Result<HashMap<String, Patch>> {
    let mut patches = HashMap::new();
    let mut budget = if prepare { 24 << 20 } else { 0 };
    if workbook.is_empty() || z.index_for_name(SS).is_none() {
        return Ok(patches);
    }
    web_step!(BlankScan);
    let Ok(count) = input::styles(BufReader::new(z.by_name(SS)?)) else {
        return Ok(patches);
    };
    let mut sheets = Vec::new();
    for index in 0..z.len() {
        let f = z.by_index_raw(index)?;
        if !f.name().starts_with("xl/worksheets/") || !f.name().ends_with(".xml") {
            continue;
        }
        let name = f.name().to_owned();
        let size = f.size();
        drop(f);
        if let Ok((notes, drawing)) = input::relationships(z, &name) {
            sheets.push(Sheet {
                index,
                name,
                size,
                notes,
                drawing,
            });
        }
    }
    // Pair large sheets, but restore archive order before resolving references.
    sheets.sort_by_key(|s| std::cmp::Reverse(s.size));
    let mut found = Vec::new();
    for batch in sheets.chunks(2) {
        let results = parallel::run(
            runtime.workers,
            z,
            batch,
            s,
            |sheet| sheet.size,
            |z, sheet, s| {
                web_step!(BlankScan);
                let mut probe = open::Probe::default();
                let layout = discover_sheet(z, sheet, &mut probe, count, s)?;
                Ok((layout, probe.clean(sheet.size)))
            },
        )?;
        for (sheet, (result, clean)) in batch.iter().zip(results) {
            if clean {
                views.clean.insert(sheet.name.clone());
            }
            if let Some((layout, projection)) = result {
                views.save(&sheet.name, projection);
                found.push((sheet, layout));
            }
        }
    }
    found.sort_by_key(|(sheet, _)| sheet.index);
    let mut layouts: Vec<_> = found
        .into_iter()
        .map(|(sheet, layout)| (sheet.name.clone(), sheet.size, layout))
        .collect();
    if layouts.is_empty() {
        return Ok(patches);
    }
    web_step!(BlankRefs);
    if let Err(err) = references::protect(z, workbook, &mut layouts, s, views) {
        if err.is::<std::io::Error>() {
            return Err(err);
        }
        d.metrics.insert("blank_unresolved_references".into(), 1);
        for (_, _, layout) in &mut layouts {
            for c in &mut layout.columns {
                c.referenced = true;
            }
        }
    }
    layouts.retain(|(_, _, layout)| layout.candidate());
    let mut layouts = layouts.into_iter();
    while !layouts.as_slice().is_empty() {
        let batch: Vec<_> = layouts.by_ref().take(2).collect();
        let results = parallel::run(
            runtime.workers,
            z,
            &batch,
            s,
            |item| item.1,
            |z, (name, size, layout), s| {
                web_step!(BlankPlan);
                let mut cache = SheetCache::default();
                let cached = if let Some(view) = views.replay(name) {
                    let xml = view.data.as_slice();
                    let input = Input::new(xml, xml.len() as u64, name, &|_| {}, "blank-plan");
                    layout.replay(input, view, |bytes| cache.push(bytes, budget, runtime))?
                } else {
                    None
                };
                let summary = if let Some(summary) = cached {
                    emit(s, "blank-plan", name, *size, *size, "bytes");
                    summary
                } else {
                    cache = SheetCache::default();
                    let source = Input::new(z.by_name(name)?, *size, name, s, "blank-plan");
                    layout.rewrite(source, |bytes| cache.push(bytes, budget, runtime))?
                };
                let mut remaining = budget;
                let encoded = cache.finish(&mut remaining)?;
                Ok((summary, encoded, budget - remaining))
            },
        )?;
        for ((name, _, layout), (summary, encoded, bytes)) in batch.into_iter().zip(results) {
            if summary.saved <= 0 || summary.count() == 0 {
                continue;
            }
            d.metrics
                .insert(format!("{name}:blank_xml_saved"), summary.saved as usize);
            d.metrics
                .insert(format!("{name}:blank_horizontal"), summary.horizontal);
            d.metrics
                .insert(format!("{name}:blank_vertical"), summary.vertical);
            d.metrics
                .insert(format!("{name}:blank_lossless"), summary.lossless);
            d.metrics
                .insert(format!("{name}:blank_inherited"), summary.inherited);
            d.metrics.insert(
                format!("{name}:blank_discarded"),
                summary.count() - summary.lossless,
            );
            d.add(
                rules::BLANK_STYLES,
                &name,
                summary.count(),
                &summary.effect(),
            );
            // Charge the shared cache in archive order, regardless of finish order.
            let cached = if bytes <= budget {
                budget -= bytes;
                encoded
            } else {
                None
            };
            patches.insert(
                name,
                Patch {
                    layout,
                    summary,
                    cached,
                },
            );
        }
    }
    Ok(patches)
}

#[cfg(test)]
mod tests;
