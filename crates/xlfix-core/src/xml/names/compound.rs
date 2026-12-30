//! Prove error propagation for a subset of workbook formulas. A false result
//! means "unknown". Never evaluate names, cell contents or external links.
use super::{LazyLock, Regex};

// Match complete literals and sheet qualifiers before looking for an error.
// In particular neither "#REF!" nor '#REF!'!B2 is a broken reference.
static ATOM: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r#"^(?:"(?:""|[^"])*"|(?:(?:'(?:''|[^'])+'|(?:\[[0-9]+\])?[\w.]+)!)?(?:(#REF!)|[\w.$\\]+))"#,
    )
    .unwrap()
});

pub(super) fn always_errors(text: &str) -> bool {
    let mut p = Parser {
        rest: text.trim_start(),
    };
    p.union(0) == Some(true) && p.rest.is_empty()
}

struct Parser<'a> {
    rest: &'a str,
}

impl Parser<'_> {
    fn take(&mut self, s: &str) -> bool {
        if let Some(rest) = self.rest.strip_prefix(s) {
            self.rest = rest.trim_start();
            true
        } else {
            false
        }
    }

    // A comma outside a call joins areas. Keep mixed lists even if one
    // member is broken. Inside a call it separates independent arguments.
    fn union(&mut self, depth: usize) -> Option<bool> {
        let mut all = self.expr(depth)?;
        while self.take(",") {
            all &= self.expr(depth)?;
        }
        Some(all)
    }

    fn expr(&mut self, depth: usize) -> Option<bool> {
        if depth > 48 {
            return None;
        }
        // All supported operators propagate errors from either operand, so
        // precedence doesn't affect this one property.
        let mut error = false;
        loop {
            while self.take("+") || self.take("-") {}
            if self.take("(") {
                error |= self.union(depth + 1)?;
                if !self.take(")") {
                    return None;
                }
            } else {
                let c = ATOM.captures(self.rest)?;
                let (atom, broken) = (c.get(0)?.as_str(), c.get(1).is_some());
                self.rest = &self.rest[atom.len()..];
                if self.take("(") {
                    error |= self.call(atom, depth + 1)?;
                } else {
                    error |= broken;
                    self.rest = self.rest.trim_start();
                }
            }
            self.take("%");
            if ![
                "+", "-", "*", "/", "^", "&", ":", "<>", "<=", ">=", "<", ">", "=",
            ]
            .into_iter()
            .any(|op| self.take(op))
            {
                return Some(error);
            }
        }
    }

    fn call(&mut self, name: &str, depth: usize) -> Option<bool> {
        let mut args = Vec::new();
        loop {
            if args.len() == 255 {
                return None;
            }
            args.push(if self.rest.starts_with([',', ')']) {
                false
            } else {
                self.expr(depth)?
            });
            if self.take(")") {
                break;
            }
            if !self.take(",") {
                return None;
            }
        }
        let any = args.contains(&true);
        Some(match (name.to_ascii_uppercase().as_str(), args.len()) {
            ("SUM" | "MIN" | "MAX" | "AVERAGE" | "PRODUCT", _) => any,
            ("ABS" | "YEAR" | "MONTH" | "DAY" | "TRIM" | "ROW" | "COLUMN", 1)
            | ("TEXT" | "EOMONTH", 2)
            | ("MID" | "DATE", 3) => any,
            ("OFFSET", 3..=5) | ("INDEX", 2..=4) | ("INDIRECT", 1..=2) => args[0],
            ("VLOOKUP" | "HLOOKUP", 3..=4) | ("MATCH", 2..=3) => args[1],
            ("IF", 2..=3) => args[0] || (args.len() == 3 && args[1] && args[2]),
            ("IFERROR", 2) => args[0] && args[1],
            ("OR" | "AND", _) => args.iter().all(|&e| e),
            ("COUNT" | "COUNTA" | "COUNTIF" | "ISERROR" | "ISREF" | "ISNA", _) => false,
            _ => return None,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_complete_proofs_are_accepted() {
        for value in [
            "SUM(#REF!,B2)",
            "sum(B2, (#REF! + 1))",
            "1 + #REF! * B2",
            "('O''Brien'!#REF!,[12]Data!#REF!)",
            "#REF!,#REF!",
            "OFFSET(#REF!,,,COUNTA(#REF!)-1,1)",
            "#REF!:INDEX(#REF!,COUNTA(#REF!))",
            "IF(A1,#REF!,ABS(#REF!))",
            "OR(MONTH(#REF!)=3,MONTH(#REF!)=6)",
            "INDIRECT(#REF!)",
        ] {
            assert!(always_errors(value), "{value}");
        }
        for value in [
            "IFERROR(#REF!,B2)",
            "IF(A1,#REF!,0)",
            "IF(0,#REF!)",
            "COUNT(#REF!)",
            "SUM(ISERROR(#REF!),1)",
            "SUM(COUNTA(#REF!),2)",
            "IFERROR(SUM(#REF!),0)",
            "A1,#REF!",
            "#REF!,A1",
            "\"#REF!\"",
            "'#REF!'!B2",
            "SUM(\"a\"\"#REF!\",2)",
            "#REF!A1",
            "Unknown(#REF!)",
            "SUM(#REF!",
            "SUM(#REF!)junk",
            "#REF!+",
            "#REF!,",
            "Table1[#REF!]",
            "{#REF!,2}",
            "SUM(#REF!)+UNKNOWN(1)",
        ] {
            assert!(!always_errors(value), "{value}");
        }
        assert!(!always_errors(&format!(
            "{}#REF!{}",
            "(".repeat(100),
            ")".repeat(100)
        )));
    }
}
