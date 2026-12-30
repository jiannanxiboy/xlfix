//! Optional removal is a reachability query. A formula in a definition
//! contributes edges, never a root merely because its declaration exists.
use super::*;

struct Node {
    range: Range<usize>,
    sheet: Sheet,
    hidden: bool,
    live: bool,
    edges: Vec<usize>,
}

#[derive(Default)]
pub(super) struct Unused {
    nodes: Vec<Node>,
    by_name: HashMap<String, Vec<usize>>,
    owners: HashMap<String, Vec<usize>>,
    contexts: Vec<usize>,
    // Both scans visit the same declarations in document order, including
    // empty definitions and duplicates in one scope.
    next: usize,
    pub caller: Option<usize>,
}

impl Unused {
    pub fn consider(&mut self, key: &str, d: &Declaration, end: usize) {
        self.by_name
            .entry(key.to_owned())
            .or_default()
            .push(self.nodes.len());
        self.nodes.push(Node {
            range: d.start..end,
            sheet: d.sheet,
            hidden: d.hidden,
            // The standardized OOXML built-ins ARE Excel feature fields
            // (e.g. print areas), even without a second formula using them.
            live: native_field(key),
            edges: vec![],
        });
    }

    pub fn prepare(&self, metrics: &mut Metrics) {
        metrics.insert("unused_names_candidates".into(), self.nodes.len());
        metrics.insert("unused_names_scanned".into(), self.pending().into());
        metrics.insert("unused_names_removed".into(), 0);
    }

    pub fn pending(&self) -> bool {
        !self.nodes.is_empty()
    }

    pub fn begin(&mut self, empty: bool) {
        self.caller = (!empty).then_some(self.next);
        self.next += 1;
    }

    // Follow only internal ownership links, never the external data source.
    // A table formula and its query binding resolve in their owning sheet.
    pub fn link_parts(
        &mut self,
        z: &mut Archive<'_>,
        sheets: &HashMap<String, usize>,
    ) -> Result<()> {
        let mut work: Vec<_> = sheets.iter().map(|(p, &id)| (p.clone(), id)).collect();
        while let Some((path, id)) = work.pop() {
            let Some((dir, file)) = path.rsplit_once('/') else {
                continue;
            };
            let rels = format!("{dir}/_rels/{file}.rels");
            if z.index_for_name(&rels).is_none() {
                continue;
            }
            self.owners.entry(rels.clone()).or_default().push(id);
            let xml = read(z, &rels)?;
            let doc = roxmltree::Document::parse(&xml)?;
            for rel in doc.root_element().children() {
                if rel.attribute("TargetMode") == Some("External")
                    || !matches!(
                        rel.attribute("Type").and_then(|t| t.rsplit('/').next()),
                        Some(
                            "table"
                                | "queryTable"
                                | "drawing"
                                | "vmlDrawing"
                                | "chart"
                                | "ctrlProp"
                                | "control"
                        )
                    )
                {
                    continue;
                }
                let Some(target) = rel.attribute("Target") else {
                    continue;
                };
                let Some(child) = relationships::resolve(dir, target) else {
                    continue;
                };
                let owners = self.owners.entry(child.clone()).or_default();
                if !owners.contains(&id) {
                    owners.push(id);
                    work.push((child, id));
                }
            }
        }
        Ok(())
    }

    pub fn set_part(&mut self, path: &str) {
        self.contexts.clear();
        if let Some(ids) = self.owners.get(path) {
            self.contexts.extend_from_slice(ids);
        }
    }

    pub fn reference(&mut self, key: &str, sheet: Sheet) {
        if sheet.is_none() && !self.contexts.is_empty() {
            for i in 0..self.contexts.len() {
                self.resolve(key, Some(self.contexts[i]));
            }
        } else {
            self.resolve(key, sheet);
        }
    }

    fn resolve(&mut self, key: &str, sheet: Sheet) {
        let Some(ids) = self.by_name.get(key) else {
            return;
        };
        let resolved = sheet.filter(|_| ids.iter().any(|&id| self.nodes[id].sheet == sheet));
        for &target in ids {
            // An unknown owner is not proof that only the global name is live.
            if sheet.is_some() && self.nodes[target].sheet != resolved {
                continue;
            }
            if let Some(source) = self.caller {
                if let Some(node) = self.nodes.get_mut(source) {
                    node.edges.push(target);
                }
            } else {
                self.nodes[target].live = true;
            }
        }
    }

    pub fn finish(mut self, metrics: &mut Metrics, ambiguous: bool, dynamic: bool) -> Ranges {
        let blocked = ambiguous || self.next != self.nodes.len();
        metrics.insert("unused_names_blocked".into(), blocked.into());
        metrics.insert("unused_names_dynamic".into(), dynamic.into());
        let mut work: Vec<_> = self
            .nodes
            .iter()
            .enumerate()
            .filter_map(|(id, n)| n.live.then_some(id))
            .collect();
        metrics.insert("unused_names_roots".into(), work.len());
        while let Some(id) = work.pop() {
            for target in std::mem::take(&mut self.nodes[id].edges) {
                if !std::mem::replace(&mut self.nodes[target].live, true) {
                    work.push(target);
                }
            }
        }
        let mut ranges = vec![];
        let (mut visible, mut local) = (0, 0);
        if !blocked {
            for node in self.nodes {
                if !node.live {
                    visible += usize::from(!node.hidden);
                    local += usize::from(node.sheet.is_some());
                    ranges.push(node.range);
                }
            }
        }
        metrics.insert("unused_names_visible".into(), visible);
        metrics.insert("unused_names_local".into(), local);
        metrics.insert("unused_names_removed".into(), ranges.len());
        ranges
    }
}

// LET and LAMBDA declare parameters inside a formula. A LET initializer
// still sees the outer binding. Explicit sheet qualifiers bypass parameters.
pub(super) struct Binding<'a> {
    name: &'a str,
    declaration: Range<usize>,
    body: Range<usize>,
}

impl Binding<'_> {
    pub fn shadows(&self, word: &str, index: usize) -> bool {
        (self.declaration.contains(&index) || self.body.contains(&index))
            && self.name.to_uppercase() == word
    }
}

pub(super) fn bind<'a>(text: &'a str, start: usize, lambda: bool, locals: &mut Vec<Binding<'a>>) {
    let mut depth = 0;
    let mut quote = None;
    let mut args = vec![];
    let mut left = start;
    for (offset, ch) in text[start..].char_indices() {
        let pos = start + offset;
        if let Some(end) = quote {
            if ch == end {
                quote = None;
            }
            continue;
        }
        match ch {
            '"' | '\'' => quote = Some(ch),
            '(' | '[' | '{' => depth += 1,
            ')' | ',' | ';' if depth == 0 => {
                args.push(left..pos);
                left = pos + 1;
                if ch == ')' {
                    break;
                }
            }
            ')' | ']' | '}' if depth > 0 => depth -= 1,
            _ => (),
        }
    }
    let Some(body) = args.last() else { return };
    let step = if lambda { 1 } else { 2 };
    if !(args.len() - 1).is_multiple_of(step) {
        return;
    }
    for i in (0..args.len() - 1).step_by(step) {
        let declaration = args[i].clone();
        let name = text[declaration.clone()].trim();
        if valid(name) {
            let from = if lambda {
                body.start
            } else {
                args[i + 2].start
            };
            locals.push(Binding {
                name,
                declaration,
                body: from..body.end,
            });
        }
    }
}

// Formula syntax, not a filter on declarations. A bare ROUND can refer
// to a name; ROUND(...) invokes Excel. Unknown calls may be named LAMBDAs.
pub(super) fn non_name(key: &str, rest: &str) -> bool {
    matches!(key, "TRUE" | "FALSE")
        || (rest.starts_with('(')
            && matches!(
                key,
                "AND"
                    | "OR"
                    | "NOT"
                    | "IF"
                    | "IFS"
                    | "IFERROR"
                    | "IFNA"
                    | "SWITCH"
                    | "ISERROR"
                    | "ISNA"
                    | "ISREF"
                    | "ISNUMBER"
                    | "ISTEXT"
                    | "ISBLANK"
                    | "AVERAGE"
                    | "AVERAGEIF"
                    | "AVERAGEIFS"
                    | "MIN"
                    | "MAX"
                    | "PRODUCT"
                    | "SUMIF"
                    | "SUMIFS"
                    | "SUMPRODUCT"
                    | "COUNT"
                    | "COUNTA"
                    | "COUNTBLANK"
                    | "COUNTIF"
                    | "COUNTIFS"
                    | "ROUND"
                    | "ROUNDUP"
                    | "ROUNDDOWN"
                    | "INT"
                    | "SQRT"
                    | "MOD"
                    | "POWER"
                    | "SUBTOTAL"
                    | "AGGREGATE"
                    | "RAND"
                    | "DAY"
                    | "EOMONTH"
                    | "EDATE"
                    | "NOW"
                    | "TODAY"
                    | "TIME"
                    | "WEEKDAY"
                    | "TEXT"
                    | "TRIM"
                    | "LEN"
                    | "MID"
                    | "LEFT"
                    | "RIGHT"
                    | "FIND"
                    | "SEARCH"
                    | "CONCATENATE"
                    | "VALUE"
                    | "UPPER"
                    | "LOWER"
                    | "REPLACE"
                    | "SUBSTITUTE"
                    | "ROW"
                    | "ROWS"
                    | "COLUMN"
                    | "COLUMNS"
                    | "ADDRESS"
                    | "OFFSET"
                    | "MATCH"
                    | "HLOOKUP"
                    | "LOOKUP"
                    | "XLOOKUP"
                    | "CHOOSE"
                    | "INDIRECT"
                    | "EVALUATE"
                    | "HYPERLINK"
                    | "LET"
                    | "LAMBDA"
                    | "FILTER"
                    | "SORT"
                    | "UNIQUE"
            ))
}
