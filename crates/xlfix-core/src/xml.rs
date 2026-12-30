mod blanks;
mod blocks;
mod display;
mod links;
mod names;
mod open;
mod relationships;
mod shared;
mod sheets;
mod styles;
mod text;
mod writer;

use super::*;
#[cfg(any(target_arch = "wasm32", feature = "client-diagnostics", test))]
pub(crate) use display::worksheet_paths;
use names::{Names, Part};
pub(crate) use names::{dead_finding, unused_finding};
use regex::Regex;
#[cfg(any(target_arch = "wasm32", feature = "client-diagnostics", test))]
pub(crate) use relationships::resolve as resolve_part;
use relationships::{has_queries, query, read, targets};
use shared::Archive;
use std::collections::HashMap;
use std::ops::Range;
use text::{literals, scan_text};
use writer::SheetCache;

const BLOCK: usize = 1 << 20;

const WB: &str = "xl/workbook.xml";
const SS: &str = "xl/styles.xml";
const ONE: &str = "xl/worksheets/sheet1.xml";
const LONG: &str = "ThisSheetNameIsDeliberatelyLongerThanThirtyOneCharacters";

#[derive(Default)]
pub(super) struct Book {
    // Number of external-link directories and their table-name records.
    #[cfg(any(target_arch = "wasm32", feature = "client-diagnostics", test))]
    pub(crate) link_totals: (usize, usize),
    bindings: String,
    control: Option<Range<usize>>,
    invalid_refs: Vec<Range<usize>>,
    styles: styles::Edits,
    sheets: HashMap<String, open::Patch>,
    links: HashMap<String, links::Patch>,
    names: names::Edits,
    blanks: HashMap<String, blanks::Patch>,
}

pub(super) fn scan(
    f: &mut File,
    d: &mut Diagnosis,
    scope: Scope,
    mode: Scan,
    s: &Sink,
) -> Result<Book> {
    let runtime = f.runtime();
    let mut z = shared::open(f)?;
    if scope == Scope::Repair {
        // Repair does not build reference views. Its worksheet probes can
        // start immediately, independently of the workbook and link tables.
        let metadata = z.clone();
        let (mut book, patches) =
            open::run(runtime.workers, &mut z, &Default::default(), s, || {
                scan_book(metadata, d, scope, mode, runtime, s)
            })?;
        book.sheets = patches;
        book.report_sheets(d, z.file_names());
        return Ok(book);
    }
    scan_book(z, d, scope, mode, runtime, s)
}

fn scan_book(
    mut z: Archive<'_>,
    d: &mut Diagnosis,
    scope: Scope,
    mode: Scan,
    runtime: platform::Runtime,
    s: &Sink,
) -> Result<Book> {
    web_step!(Workbook);
    let inspect_names = scope >= rules::DEAD_NAMES.scope || scope >= rules::COMPACT_LINKS.scope;
    let steps = if inspect_names { 4 } else { 2 };
    emit(s, "workbook", WB, 0, steps, "steps");
    let mut b = Book::default();
    let mut candidates = Names::default();
    candidates.count_only = !mode.name_details;
    if mode.unused_names {
        candidates.enable_unused();
    }
    let mut external = false;
    let mut order = Some(Vec::new());
    let size = z.by_name(WB)?.size();
    // Queries need the workbook tree to resolve scope and sheet relationships.
    let segmented = size > blocks::LIMIT && !has_queries(&z);
    let mut inspect = |offset: usize, text: &str| -> Result<()> {
        candidates.collect(text, offset)?;
        if inspect_names {
            external |= text.contains("<externalReferences>");
            if text.contains("<externalReference ") {
                match links::order(text)? {
                    Some(ids) => {
                        if let Some(all) = &mut order {
                            all.extend(ids)
                        }
                    }
                    None => order = None,
                }
            }
        }
        Ok(())
    };
    let w = if segmented {
        blocks::visit(
            &mut z.by_name(WB)?,
            size,
            WB,
            "workbook-read",
            s,
            &mut inspect,
        )?;
        String::new()
    } else {
        let w = read(&mut z, WB)?;
        inspect(0, &w)?;
        w
    };
    emit(s, "workbook", WB, 1, steps, "steps");
    let names = candidates.total;
    let sheets = candidates.sheets.len();
    let errors = candidates.errors;
    candidates.summarize(&mut d.metrics);
    d.metrics.insert("defined_names".into(), names);
    d.metrics.insert("sheets".into(), sheets);
    d.metrics.insert("ref_errors".into(), errors);
    d.add(
        rules::NAME_REF,
        WB,
        candidates.invalid_refs.len(),
        if candidates.other_address {
            "把带有单个失效地址的名称表达式规范为 #REF!，保留名称"
        } else {
            "把无效名称表达式 #REF!A1 规范为 #REF!，保留名称"
        },
    );
    b.bindings = query(&mut z, &w)?;
    if !b.bindings.is_empty() {
        d.add(
            rules::QUERY_RANGE,
            WB,
            b.bindings.matches("<definedName ").count(),
            "从查询字段恢复缺失的工作表局部名称，排除右侧未绑定列",
        )
    }
    b.invalid_refs = std::mem::take(&mut candidates.invalid_refs);
    web_step!(Styles);
    b.styles = styles::inspect(&mut z, d, s)?;
    b.control = relationships::placeholder(&mut z)?;
    if b.control.is_some() {
        d.add(
            rules::CONTROL,
            ONE,
            1,
            "解除缺少 shapeId 的占位控件，补 VML 类型；保留图形和验证规则，控件无法交互",
        )
    }
    emit(s, "workbook", WB, 2, steps, "steps");
    let protect_names = (scope >= rules::DEAD_NAMES.scope
        && mode.name_details
        && (d.metrics["dead_names_candidates"] > 0
            || (mode.extended_dead && d.metrics["single_char_names_candidates"] > 0)))
        || candidates.has_unused();
    d.metrics
        .insert("dead_names_scanned".into(), usize::from(protect_names));
    let mut views = blanks::Sheets::default();
    if mode.blanks {
        b.blanks = blanks::inspect(&mut z, &w, d, s, runtime, mode.prepare, &mut views)?;
    }
    let paths: Vec<_> = z.file_names().map(str::to_owned).collect();
    let mut link_counts = HashMap::new();
    let mut long_titles = 0;
    for name in &paths {
        if name.starts_with("xl/externalLinks/") && name.ends_with(".xml") {
            web_step!(LinkTitles);
            let titles = links::titles(std::io::BufReader::new(z.by_name(name)?))?;
            #[cfg(any(target_arch = "wasm32", feature = "client-diagnostics", test))]
            {
                b.link_totals.0 += 1;
                b.link_totals.1 += titles.count;
            }
            long_titles += titles.long;
            link_counts.insert(name.as_str(), titles.count);
            if let Some(suffix) = titles.suffix {
                b.links.entry(name.clone()).or_default().title = Some(suffix);
                d.add(
                    rules::LINK_TITLE,
                    name,
                    1,
                    "缩短超长外链缓存表名至 31 字符，保留关系和索引",
                );
            }
        }
    }
    d.metrics.insert("long_external_titles".into(), long_titles);
    if scope == Scope::Repair {
        return Ok(b);
    }
    if !external || !link_counts.values().any(|&n| n >= links::MIN_TITLES) {
        order = None;
    }
    let external = order.is_some();
    let scan_refs = protect_names || external;
    let sheet_paths = if protect_names {
        candidates.paths(&mut z)?
    } else {
        HashMap::new()
    };
    if steps == 4 {
        emit(s, "workbook", WB, 3, steps, "steps");
    }
    if !scan_refs {
        if steps == 4 {
            emit(s, "workbook", WB, 4, steps, "steps");
        }
        b.inspect_sheets(runtime.workers, &mut z, &views, d, &paths, s)?;
        return Ok(b);
    }
    web_step!(References);
    let mut refs = links::References::new()?;
    {
        let mut part = Part::default();
        let mut inspect_workbook = |_: usize, text: &str| {
            if external {
                refs.inspect(text);
            }
            if protect_names {
                part.scan(&mut candidates, WB, None, text);
            }
            Ok(())
        };
        if segmented {
            blocks::visit(
                &mut z.by_name(WB)?,
                size,
                WB,
                "workbook-refs",
                s,
                &mut inspect_workbook,
            )?;
        } else {
            inspect_workbook(0, &w)?;
        }
        part.finish(&mut candidates);
    }
    drop(w);
    if steps == 4 {
        emit(s, "workbook", WB, 4, steps, "steps");
    }
    let mut buffer = Vec::new();
    for (i, name) in paths.iter().enumerate() {
        emit(s, "inspect", name, i as u64, paths.len() as u64, "parts");
        if name == WB
            || !(name.ends_with(".xml") || name.ends_with(".rels") || name.ends_with(".vml"))
        {
            continue;
        }
        web_step!(References);
        let sheet = name.starts_with("xl/worksheets/") && name.ends_with(".xml");
        let mut part = Part::default();
        let context = sheet_paths.get(name).copied();
        let check = sheet && !views.clean.contains(name) && views.get(name).is_none();
        let mut probe = open::Probe::default();
        let mut protect = |text: &str| {
            if check {
                probe.observe(text.as_bytes());
            }
            if external {
                refs.inspect(text);
            }
            if protect_names {
                part.scan(&mut candidates, name, context, text);
            }
        };
        let mut file = z.by_name(name)?;
        let size = file.size();
        if sheet && let Some(xml) = views.get(name) {
            protect(std::str::from_utf8(xml)?);
            emit(s, "scan", name, size, size, "bytes");
        } else if sheet && size > 128 << 20 {
            sheets::references(runtime.workers, &mut file, size, name, s, |bytes| {
                protect(std::str::from_utf8(bytes)?);
                Ok(())
            })?;
        } else {
            scan_text(&mut file, size, name, s, &mut buffer, protect)?;
        }
        part.finish(&mut candidates);
        if check && probe.clean(size) {
            views.clean.insert(name.clone());
        }
    }
    drop(buffer);
    b.inspect_sheets(runtime.workers, &mut z, &views, d, &paths, s)?;
    if protect_names {
        web_step!(Names);
        b.names = names::Edits::collect(candidates, &mut d.metrics);
    }
    if let Some(ids) = order {
        web_step!(LinkCache);
        refs.analyze(&mut z, &ids, &link_counts, &mut b.links, d, s)?;
    }
    b.names.report(d);
    emit(
        s,
        "inspect",
        WB,
        paths.len() as u64,
        paths.len() as u64,
        "parts",
    );
    Ok(b)
}

impl Book {
    fn inspect_sheets(
        &mut self,
        workers: usize,
        z: &mut Archive,
        views: &blanks::Sheets,
        d: &mut Diagnosis,
        paths: &[String],
        s: &Sink,
    ) -> Result<()> {
        let ((), patches) = open::run(workers, z, &views.clean, s, || Ok(()))?;
        self.sheets = patches;
        self.report_sheets(d, paths.iter().map(String::as_str));
        Ok(())
    }

    fn report_sheets<'a>(&mut self, d: &mut Diagnosis, paths: impl Iterator<Item = &'a str>) {
        for name in paths {
            let patch = self.sheets.get(name);
            if (patch.is_some() || (name == ONE && self.control.is_some()))
                && self.blanks.remove(name).is_some()
            {
                d.findings
                    .retain(|f| f.rule != rules::BLANK_STYLES.id || f.object != name);
                d.metrics.retain(|k, _| {
                    !k.strip_prefix(name)
                        .is_some_and(|t| t.starts_with(":blank_"))
                });
            }
            if let Some(patch) = patch {
                d.add(
                    rules::FORMULA,
                    name,
                    patch.formulas.len(),
                    "移除公式 XML 中多余的前导等号",
                );
                d.add(
                    rules::COPIES,
                    name,
                    patch.copies.len(),
                    "打印份数由 0 调为 1",
                );
            }
        }
    }
}
