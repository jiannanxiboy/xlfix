//! Resolve formula references and distinguish them from literal text.
use super::{Caller, Names, Sheet, unused};
use regex::Regex;
use std::sync::LazyLock;

// Preserve quoted sheet titles, doubled quotes and the full Unicode word.
// Unresolved qualifiers and workbook-level expressions have no unique sheet.
static TOKEN: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r#""(?:""|[^"])*"|'(?:''|[^'])*'|\[[^\]]*\]|#[A-Za-z0-9/]+[!?]?|[\w\p{N}.\\]+|[!"']"#,
    )
    .unwrap()
});
static WORD: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[\w\p{N}.\\]+").unwrap());

impl Names {
    pub(super) fn weak(&mut self, text: &str) {
        for w in WORD.find_iter(text) {
            if let Some(g) = self.groups.get_mut(&w.as_str().to_uppercase()) {
                g.text = true;
            }
        }
    }

    fn reference(&mut self, key: &str, scope: Sheet, caller: Option<Caller>) {
        let Some(g) = self.groups.get_mut(key) else {
            return;
        };
        // A local declaration shadows the global one. Where the caller is
        // unknown (chart, global alias, unresolved relationship), keep all.
        let resolved =
            scope.filter(|_| g.other.contains(&scope) || g.broken.iter().any(|d| d.scope == scope));
        for d in &mut g.broken {
            if scope.is_none() || d.scope == resolved {
                // Single-character and regular actions can be applied separately.
                if let Some(c) = caller.filter(|c| c.single == g.single) {
                    self.dependencies
                        .entry(c.start)
                        .or_default()
                        .push(d.range.start);
                } else {
                    d.referenced = true;
                }
            }
        }
    }

    pub(super) fn formula(&mut self, text: &str, scope: Sheet, caller: Option<Caller>) {
        let mut qualifier = None;
        let mut external = false;
        let mut locals = vec![];
        for token in TOKEN.find_iter(text) {
            let word = token.as_str();
            let rest = text[token.end()..].trim_start();
            if word == "!" {
                continue;
            }
            if word == "'" || word == "\"" {
                self.ambiguous = true;
                return;
            }
            if word.starts_with('"') {
                self.weak(word);
                continue;
            }
            if rest.starts_with('!') {
                let title = word.trim_matches('\'').replace("''", "'").to_uppercase();
                let before = text[..token.start()].trim_end();
                external = (title.contains(']') && !title.contains("[0]"))
                    || (before.ends_with(']') && !before.ends_with("[0]"));
                let ambiguous = before.ends_with(':') || title.contains(':');
                qualifier = Some(if ambiguous {
                    None
                } else {
                    self.sheets.iter().position(|(s, _)| *s == title)
                });
                continue;
            }
            let qualified = qualifier.is_some();
            let context = qualifier.take().unwrap_or(scope);
            let foreign = std::mem::take(&mut external);
            if word.starts_with(['#', '[', '\'']) || word.starts_with(|c: char| c.is_ascii_digit())
            {
                continue;
            }
            let key = word.to_uppercase();
            if let Some(args) = rest.strip_prefix('(') {
                match key.trim_start_matches("_XLFN.") {
                    function @ ("LAMBDA" | "LET") if self.unused.is_some() && !qualified => {
                        unused::bind(
                            text,
                            text.len() - args.len(),
                            function == "LAMBDA",
                            &mut locals,
                        );
                    }
                    "INDIRECT" | "EVALUATE" | "HYPERLINK" => {
                        let arg = args.trim_start();
                        if !arg.starts_with("#REF!)") {
                            if let Some(target) = literal_target(arg) {
                                let target = target.strip_prefix('#').unwrap_or(&target);
                                if !target.contains("://") {
                                    self.formula(target, context, caller);
                                }
                            } else {
                                self.dynamic = true;
                            }
                        }
                    }
                    _ => (),
                }
            }
            // Only skip recognized, unqualified built-ins in call position.
            // Bare names, intersections and user functions still count.
            if (!qualified
                && text[token.end()..].starts_with('(')
                && matches!(
                    key.as_str(),
                    "SUM" | "DATE" | "YEAR" | "ABS" | "INDEX" | "MONTH" | "VLOOKUP"
                ))
                || address(word, &text[..token.start()], &text[token.end()..])
            {
                continue;
            }
            if let Some(u) = &mut self.unused
                && !foreign
                && !text[token.end()..].starts_with('[')
                && (qualified
                    || (!unused::non_name(&key, &text[token.end()..])
                        && !locals.iter().any(|v| v.shadows(&key, token.start()))))
            {
                u.reference(&key, context);
            }
            self.reference(&key, context, caller);
        }
    }
}

fn column(word: &str) -> bool {
    (1..=3).contains(&word.len())
        && word.bytes().all(|c| c.is_ascii_alphabetic())
        && (word.len() < 3 || word.to_ascii_uppercase().as_str() <= "XFD")
}

// TOKEN splits on '$' and ':'. Exclude an isolated column token only when
// the rest of an A1 address or both endpoints of a whole-column range fit.
fn address(word: &str, left: &str, right: &str) -> bool {
    if !column(word) {
        return false;
    }
    if let Some(row) = right.strip_prefix('$') {
        return WORD.find(row).is_some_and(|m| {
            m.start() == 0
                && m.as_str()
                    .parse::<u32>()
                    .is_ok_and(|v| (1..=1_048_576).contains(&v))
        });
    }
    if let Some(end) = right.strip_prefix(':') {
        let end = end.strip_prefix('$').unwrap_or(end);
        return WORD.find(end).is_some_and(|m| {
            m.start() == 0 && column(m.as_str()) && !end[m.end()..].starts_with(['$', '!', '('])
        });
    }
    let left = left.strip_suffix('$').unwrap_or(left);
    if let Some(start) = left.strip_suffix(':') {
        let start = start
            .rsplit(|c: char| !(c.is_alphanumeric() || matches!(c, '_' | '.' | '\\')))
            .next()
            .unwrap_or("");
        return column(start) && !right.starts_with('(');
    }
    false
}

// Only resolve a complete sequence of literal strings joined with &.
// For a cell, a function, or any unknown input, do not guess its value.
fn literal_target(mut input: &str) -> Option<String> {
    let mut out = String::new();
    loop {
        let t = TOKEN.find(input)?;
        if t.start() != 0 || !t.as_str().starts_with('"') || t.len() < 2 {
            return None;
        }
        out.push_str(&t.as_str()[1..t.len() - 1].replace("\"\"", "\""));
        input = input[t.end()..].trim_start();
        if input.starts_with([',', ')', ';']) {
            return Some(out);
        }
        input = input.strip_prefix('&')?.trim_start();
    }
}
