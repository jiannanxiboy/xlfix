//! Index declarations by spelling and sheet. Only the original byte ranges are
//! edited. Formula and text evidence are collected separately, before deciding.
mod actions;
mod compound;
mod events;
mod formula;
mod unused;

use super::*;
pub(super) use actions::{Edits, without_ranges};
pub(crate) use actions::{dead_finding, unused_finding};
use anyhow::Context;
pub(super) use events::Part;
use quick_xml::{
    Reader,
    events::{BytesStart, Event},
};
use std::{collections::HashSet, sync::LazyLock};
type Ranges = Vec<Range<usize>>;

type Sheet = Option<usize>;
type Metrics = std::collections::BTreeMap<String, usize>;

#[derive(Clone, Copy)]
struct Caller {
    start: usize,
    single: bool,
}

#[derive(Default)]
pub(super) struct Names {
    pub(super) other_address: bool,
    pub(super) invalid_refs: Vec<Range<usize>>,
    pub(super) total: usize,
    pub(super) count_only: bool,
    pub(super) errors: usize,
    pub(super) sheets: Vec<(String, String)>,
    groups: HashMap<String, Group>,
    unused: Option<unused::Unused>,
    dependencies: HashMap<usize, Vec<usize>>,
    stats: Metrics,
    collecting: Option<Declaration>,
    in_names: bool,
    depth: usize,
    workbook: bool,
    ambiguous: bool,
    dynamic: bool,
}

#[derive(Default)]
struct Group {
    broken: Vec<Definition>,
    other: HashSet<Sheet>,
    single: bool,
    text: bool,
    uncertain: bool,
}

impl Group {
    fn conflict(&self, scope: Sheet) -> bool {
        self.other.contains(&scope)
            || self.other.contains(&None)
            || (self.single
                && (!self.other.is_empty()
                    || self
                        .broken
                        .windows(2)
                        .any(|w| w[0].compound != w[1].compound)))
    }
}

struct Definition {
    compound: Option<String>,
    scope: Sheet,
    hidden: bool,
    range: Range<usize>,
    referenced: bool,
}

#[derive(Default)]
struct Declaration {
    start: usize,
    body: usize,
    markup: bool,
    name: String,
    sheet: Sheet,
    hidden: bool,
    special: bool,
    value: String,
}

fn attr(e: &BytesStart, key: &[u8]) -> Result<Option<String>> {
    for a in e.attributes() {
        let a = a?;
        if a.key.local_name().as_ref() == key {
            return Ok(Some(a.unescape_value()?.into_owned()));
        }
    }
    Ok(None)
}

// The XML input is already split at tag boundaries. Ancestors can start in
// earlier blocks. The relevant open element and its text live across calls.
fn fragment(text: &str) -> Reader<&[u8]> {
    let mut r = Reader::from_str(text);
    r.config_mut().allow_unmatched_ends = true;
    r.config_mut().check_end_names = false;
    r
}

impl Names {
    pub(super) fn enable_unused(&mut self) {
        self.unused.get_or_insert_default();
    }

    pub(super) fn has_unused(&self) -> bool {
        self.unused.as_ref().is_some_and(unused::Unused::pending)
    }

    fn finish_unused(&mut self, metrics: &mut Metrics) -> Ranges {
        self.unused.take().map_or_else(Vec::new, |u| {
            u.finish(metrics, self.ambiguous, self.dynamic)
        })
    }

    pub(super) fn collect(&mut self, text: &str, base: usize) -> Result<()> {
        let base = base + if text.starts_with('\u{feff}') { 3 } else { 0 };
        let text = text.strip_prefix('\u{feff}').unwrap_or(text);
        let mut r = fragment(text);
        loop {
            let pos = base + r.buffer_position() as usize;
            let event = r.read_event()?;
            match event {
                Event::Start(ref e) | Event::Empty(ref e) => {
                    ensure!(self.collecting.is_none(), "nested definedName content");
                    let empty = matches!(event, Event::Empty(_));
                    if self.depth == 0 {
                        self.workbook = e.local_name().as_ref() == b"workbook";
                    }
                    match e.local_name().as_ref() {
                        b"sheet" if self.depth == 2 => self.sheets.push((
                            attr(e, b"name")?.unwrap_or_default().to_uppercase(),
                            attr(e, b"id")?.unwrap_or_default(),
                        )),
                        b"definedNames" if self.workbook && self.depth == 1 => {
                            self.in_names = !empty
                        }
                        b"definedName" if self.in_names && self.depth == 2 => {
                            let mut d = Declaration {
                                start: pos,
                                body: base + r.buffer_position() as usize,
                                ..Default::default()
                            };
                            for a in e.attributes() {
                                let a = a?;
                                let value = a.unescape_value()?;
                                match a.key.as_ref() {
                                    b"name" => d.name = value.into_owned(),
                                    b"hidden" => match &*value {
                                        "1" | "true" => d.hidden = true,
                                        "0" | "false" => (),
                                        _ => d.special = true,
                                    },
                                    b"localSheetId" => d.sheet = Some(value.parse()?),
                                    b"comment" | b"description" => (),
                                    _ => d.special = true,
                                }
                            }
                            if empty {
                                self.add(d, base + r.buffer_position() as usize);
                            } else {
                                self.collecting = Some(d);
                            }
                        }
                        _ => (),
                    }
                    self.depth += usize::from(!empty);
                }
                Event::Text(t) => {
                    if let Some(d) = &mut self.collecting {
                        d.value.push_str(&t.unescape()?);
                    }
                }
                Event::CData(t) => {
                    if let Some(d) = &mut self.collecting {
                        d.value.push_str(std::str::from_utf8(&t)?);
                    }
                }
                Event::Comment(_) | Event::PI(_) => {
                    if let Some(d) = &mut self.collecting {
                        d.markup = true;
                    }
                }
                Event::End(e) => {
                    self.depth = self.depth.checked_sub(1).context("unexpected XML end")?;
                    match e.local_name().as_ref() {
                        b"definedName" if self.in_names && self.depth == 2 => {
                            let d = self.collecting.take().context("unmatched definedName")?;
                            if let Some(address) = d.value.trim().strip_prefix("#REF!")
                                && !d.markup
                                && !d.name.is_empty()
                                && broken_address(address)
                            {
                                self.other_address |= address != "A1";
                                self.invalid_refs.push(d.body..pos);
                            }
                            self.add(d, base + r.buffer_position() as usize);
                        }
                        b"definedNames" if self.depth == 1 => self.in_names = false,
                        _ => (),
                    }
                }
                Event::Eof => return Ok(()),
                _ => (),
            }
        }
    }

    fn add(&mut self, d: Declaration, end: usize) {
        self.total += 1;
        if self.count_only {
            self.errors += usize::from(d.value == "#REF!");
            return;
        }
        let key = d.name.to_uppercase();
        let single = d.name.chars().count() == 1;
        let special = d.special || d.sheet.is_some_and(|id| id >= self.sheets.len());
        if let Some(u) = &mut self.unused {
            u.consider(&key, &d, end);
        }
        let reserved = builtin(&key);
        let group = self.groups.entry(key).or_default();
        group.uncertain |= special;
        let compound = if d.value == "#REF!" {
            self.errors += 1;
            None
        } else {
            let contains_ref = d.value.contains("#REF!");
            if contains_ref {
                *self.stats.entry("compound".into()).or_default() += 1;
            }
            if !contains_ref || !compound::always_errors(&d.value) {
                group.other.insert(d.sheet);
                return;
            }
            *self.stats.entry("compound_proven".into()).or_default() += 1;
            Some(d.value)
        };
        if single {
            *self.stats.entry("single".into()).or_default() += 1;
        }
        let reason = if reserved {
            "reserved"
        } else if !valid(&d.name) || matches!(d.name.as_str(), "C" | "c" | "R" | "r") {
            "unsupported"
        } else if special {
            "special"
        } else {
            if (!group.broken.is_empty() && single != group.single)
                || group.broken.iter().any(|e| e.scope == d.sheet)
            {
                group.uncertain = true;
            }
            group.single = single;
            group.broken.push(Definition {
                compound,
                scope: d.sheet,
                hidden: d.hidden,
                range: d.start..end,
                referenced: false,
            });
            return;
        };
        group.uncertain = true;
        *self.stats.entry(reason.into()).or_default() += 1;
    }

    pub(super) fn summarize(&mut self, metrics: &mut Metrics) {
        self.ambiguous |= self.collecting.is_some() || self.in_names || self.depth != 0;
        if let Some(u) = &mut self.unused {
            u.prepare(metrics);
        }
        metrics.insert(
            "ref_error_per_mille".into(),
            self.errors.saturating_mul(1000) / self.total.max(1),
        );
        for key in [
            "compound",
            "compound_proven",
            "reserved",
            "single",
            "unsupported",
            "special",
        ] {
            metrics.insert(
                format!("dead_names_{key}"),
                self.stats.get(key).copied().unwrap_or(0),
            );
        }
        self.groups.retain(|_, g| !g.broken.is_empty());
        for (single, prefix) in [(false, "dead_names"), (true, "single_char_names")] {
            let groups = self.groups.values().filter(|g| g.single == single);
            metrics.insert(format!("{prefix}_candidate_keys"), groups.clone().count());
            metrics.insert(
                format!("{prefix}_candidates"),
                groups.map(|g| g.broken.len()).sum(),
            );
        }
    }

    pub(super) fn paths(&mut self, z: &mut Archive<'_>) -> Result<HashMap<String, usize>> {
        let mut paths = HashMap::new();
        for (id, target) in targets(z, "xl/_rels/workbook.xml.rels", "worksheet")? {
            if let Some(index) = self.sheets.iter().position(|(_, key)| *key == id)
                && let Some(path) = relationships::resolve("xl", &target)
            {
                ensure!(
                    paths.insert(path, index).is_none(),
                    "ambiguous worksheet relationship"
                );
            }
        }
        if let Some(u) = &mut self.unused {
            u.link_parts(z, &paths)?;
        }
        Ok(paths)
    }

    // Use original XML offsets as stable IDs. Drop an outgoing edge only
    // after the last use of its caller disappears. Cycles remain protected.
    fn remaining_uses(&mut self) -> HashMap<usize, usize> {
        let mut uses = HashMap::<usize, usize>::new();
        for group in self.groups.values() {
            let global = group.broken.iter().find(|d| d.scope.is_none());
            for d in &group.broken {
                let id = d.range.start;
                if !self.dependencies.contains_key(&id) {
                    continue;
                }
                if d.referenced || group.uncertain || group.conflict(d.scope) {
                    uses.insert(id, 1);
                }
                // A protected global also keeps a different local definition
                // alive, including any names referenced by that local.
                if let Some(g) = global.filter(|g| g.compound != d.compound) {
                    if g.referenced {
                        uses.insert(g.range.start, 1);
                    }
                    self.dependencies.entry(g.range.start).or_default().push(id);
                }
            }
        }
        for &target in self.dependencies.values().flatten() {
            *uses.entry(target).or_default() += 1;
        }
        let mut ready: Vec<_> = self
            .dependencies
            .keys()
            .copied()
            .filter(|id| !uses.contains_key(id))
            .collect();
        while let Some(id) = ready.pop() {
            if let Some(edges) = self.dependencies.remove(&id) {
                for target in edges {
                    let count = uses.get_mut(&target).unwrap();
                    *count -= 1;
                    if *count == 0 {
                        ready.push(target);
                    }
                }
            }
        }
        uses
    }

    fn finish(mut self, metrics: &mut Metrics) -> (Ranges, Ranges) {
        let uses = self.remaining_uses();
        let referenced =
            |d: &Definition| d.referenced || uses.get(&d.range.start).is_some_and(|&n| n > 0);
        let (mut normal, mut singles) = (vec![], vec![]);
        let (mut regular_counts, mut single_counts) = (Metrics::new(), Metrics::new());
        for g in self.groups.into_values() {
            let (ranges, counts) = if g.single {
                (&mut singles, &mut single_counts)
            } else {
                (&mut normal, &mut regular_counts)
            };
            let mut keys = std::collections::BTreeSet::new();
            // Two unreferenced broken definitions can go together. If a
            // global survives, don't uncover a different error expression.
            let global = g.broken.iter().find(|d| d.scope.is_none() && referenced(d));
            for item in &g.broken {
                // Deleting a local must never expose a different global value.
                // Sibling sheets do not participate in that lookup.
                let reason = if item.referenced {
                    "referenced"
                } else if g.conflict(item.scope)
                    || global.is_some_and(|d| d.compound != item.compound)
                {
                    "conflict"
                } else if self.ambiguous || g.uncertain {
                    "uncertain"
                } else if referenced(item) {
                    "referenced"
                } else if self.dynamic {
                    "dynamic"
                } else {
                    ranges.push(item.range.clone());
                    if item.compound.is_some() {
                        *counts.entry("compound_removed".into()).or_default() += 1;
                    }
                    if g.text { "text_only" } else { "no_match" }
                };
                keys.insert(reason);
                *counts.entry(reason.into()).or_default() += 1;
                if item.hidden {
                    *counts.entry(format!("{reason}_hidden")).or_default() += 1;
                }
                if item.scope.is_some() {
                    *counts.entry(format!("{reason}_local")).or_default() += 1;
                }
            }
            for key in keys {
                *counts.entry(format!("{key}_keys")).or_default() += 1;
            }
        }
        for (prefix, counts) in [
            ("dead_names", regular_counts),
            ("single_char_names", single_counts),
        ] {
            metrics.insert(
                format!("{prefix}_compound_removed"),
                counts.get("compound_removed").copied().unwrap_or(0),
            );
            for key in [
                "referenced",
                "conflict",
                "uncertain",
                "dynamic",
                "text_only",
                "no_match",
            ] {
                for suffix in ["", "_keys", "_hidden", "_local"] {
                    let name = format!("{key}{suffix}");
                    metrics.insert(
                        format!("{prefix}_{name}"),
                        counts.get(&name).copied().unwrap_or(0),
                    );
                }
            }
        }
        normal.sort_unstable_by_key(|r| r.start);
        singles.sort_unstable_by_key(|r| r.start);
        (normal, singles)
    }
}

// Match complete Excel identifiers, never a vendor or user naming convention.
fn builtin(key: &str) -> bool {
    matches!(
        key,
        "PRINT_AREA" | "PRINT_TITLES" | "_FILTERDATABASE" | "DATABASE" | "CRITERIA" | "EXTRACT"
    ) || native_field(key)
}

fn native_field(key: &str) -> bool {
    matches!(
        key,
        "_XLNM.PRINT_AREA"
            | "_XLNM.PRINT_TITLES"
            | "_XLNM._FILTERDATABASE"
            | "_XLNM.DATABASE"
            | "_XLNM.CRITERIA"
            | "_XLNM.EXTRACT"
            | "_XLNM.RECORDER"
            | "_XLNM.AUTO_OPEN"
            | "_XLNM.AUTO_CLOSE"
            | "_XLNM.AUTO_ACTIVATE"
            | "_XLNM.AUTO_DEACTIVATE"
            | "_XLNM.DATA_FORM"
            | "_XLNM.CONSOLIDATE_AREA"
            | "_XLNM.SHEET_TITLE"
    )
}

// A deleted sheet followed by one A1 address, never a range, string or expression.
fn broken_address(address: &str) -> bool {
    address.len() <= 12 && relationships::coordinate(&address.to_ascii_uppercase()).is_some()
}

fn valid(name: &str) -> bool {
    let mut chars = name.chars();
    chars
        .next()
        .is_some_and(|c| c.is_alphabetic() || matches!(c, '_' | '\\'))
        && chars.all(|c| c.is_alphanumeric() || matches!(c, '_' | '.' | '\\'))
}

pub(super) fn query_name(name: &str) -> bool {
    static ADDRESS: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?i)^(?:[a-z]{1,3}[0-9]+|R[0-9]*C[0-9]*|R|C)$").unwrap());
    valid(name)
        && name.chars().count() <= 255
        && !builtin(&name.to_uppercase())
        && !ADDRESS.is_match(name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn split_declarations_and_formula_fragments_preserve_byte_offsets() -> Result<()> {
        let prefix = "\u{feff}<workbook><definedNames>";
        let removed = "<definedName name='清除'>#REF!</definedName>";
        let kept = "<definedName name='保留'>#REF!</definedName>";
        let suffix = "</definedNames></workbook>";
        let mut names = Names::default();
        let mut xml = String::new();
        for fragment in [
            prefix,
            "<definedName name='清除'>",
            "#REF!</definedName>",
            kept,
            suffix,
        ] {
            names.collect(fragment, xml.len())?;
            xml.push_str(fragment);
        }
        let mut part = Part::default();
        for fragment in ["<c><f>", "保&#30041;+1", "</f></c>"] {
            part.scan(&mut names, "xl/worksheets/sheet1.xml", None, fragment);
        }
        part.finish(&mut names);
        let mut d = Metrics::default();
        names.summarize(&mut d);
        let (edits, _) = names.finish(&mut d);
        assert_eq!(edits.len(), 1);
        assert_eq!(&xml[edits[0].clone()], removed);
        assert_eq!(
            without_ranges(xml, &edits)?,
            format!("{prefix}{kept}{suffix}")
        );
        Ok(())
    }

    #[test]
    fn unresolved_or_ambiguous_references_never_authorize_a_deletion() -> Result<()> {
        for body in [
            "<f>'Unknown'!Gone</f>",
            "<f>Gone",
            "<f>INDIRECT(\"Pre\"&amp;A1)</f>",
            "<f>Gone&amp;</f>",
        ] {
            let mut names = Names::default();
            names.collect("<workbook><definedNames><definedName name='gone'>#REF!</definedName></definedNames></workbook>",0)?;
            let mut part = Part::default();
            part.scan(&mut names, "xl/worksheets/sheet1.xml", Some(1), body);
            part.finish(&mut names);
            assert!(names.finish(&mut Metrics::default()).0.is_empty(), "{body}");
        }
        Ok(())
    }
}
