use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

/// Maximum kind of change, not a guarantee of safety or performance.
#[derive(Debug, Serialize, Deserialize, PartialEq, Eq, Clone, Copy, PartialOrd, Ord, Hash)]
#[serde(rename_all = "lowercase")]
pub enum Scope {
    Repair,
    Optimize,
}

#[derive(Debug, Serialize, Deserialize, PartialEq, Eq, Clone, Copy, PartialOrd, Ord, Hash)]
#[serde(rename_all = "lowercase")]
pub enum Goal {
    Recovery,
    Startup,
    Style,
    Runtime,
    Size,
}

impl Goal {
    pub const ALL: [Self; 5] = [
        Self::Recovery,
        Self::Startup,
        Self::Style,
        Self::Runtime,
        Self::Size,
    ];
}

/// Only saved plans accept historical spellings. New selections use Goal directly.
pub(crate) fn saved_goals<'de, D, C>(deserializer: D) -> Result<C, D::Error>
where
    D: serde::Deserializer<'de>,
    C: FromIterator<Goal>,
{
    use serde::de::IntoDeserializer;
    Vec::<String>::deserialize(deserializer)?
        .into_iter()
        .map(|name| match name.as_str() {
            "open" => Ok(Goal::Recovery),
            "load" => Ok(Goal::Startup),
            _ => Goal::deserialize(name.into_deserializer()),
        })
        .collect()
}

/// All modes cover multi-character names regardless of workbook size.
#[derive(Debug, Default, Serialize, Deserialize, PartialEq, Eq, Clone, Copy)]
#[serde(rename_all = "lowercase")]
pub enum DeadNames {
    /// Select the optional action via plan_with.
    #[default]
    Default,
    /// Explicitly enable the regular action (legacy spelling).
    Small,
    /// Also include eligible single-character names.
    Single,
    /// Same selection as Single, retained for existing policies.
    All,
}

impl DeadNames {
    fn is_default(&self) -> bool {
        *self == Self::Default
    }

    pub(crate) fn singles(self) -> bool {
        matches!(self, Self::Single | Self::All)
    }
}

#[derive(Debug, Serialize, Deserialize, PartialEq, Eq, Clone)]
#[serde(deny_unknown_fields)]
pub struct Policy {
    pub scope: Scope,
    #[serde(deserialize_with = "saved_goals")]
    pub goals: BTreeSet<Goal>,
    #[serde(default, skip_serializing_if = "DeadNames::is_default")]
    pub dead_names: DeadNames,
}

impl From<Scope> for Policy {
    fn from(scope: Scope) -> Self {
        Self::new(scope, Goal::ALL)
    }
}

impl Policy {
    /// Opening repairs remain eligible even when only optimizing for size.
    pub fn new(scope: Scope, goals: impl IntoIterator<Item = Goal>) -> Self {
        Self {
            scope,
            goals: goals.into_iter().chain([Goal::Recovery]).collect(),
            dead_names: DeadNames::Default,
        }
    }

    pub fn allows(&self, scope: Scope, goals: &[Goal]) -> bool {
        scope <= self.scope && goals.iter().any(|g| self.goals.contains(g))
    }

    pub fn allows_optional(&self, id: &str) -> bool {
        self.optional_rules().any(|r| r == id)
    }

    pub fn optional_rules(&self) -> impl Iterator<Item = &'static str> + '_ {
        rules::OPTIMIZATIONS
            .into_iter()
            .filter(|r| r.optional && self.allows(r.scope, r.goals))
            .map(|r| r.id)
    }

    pub fn default_optimization(&self, id: &str) -> bool {
        rules::OPTIMIZATIONS
            .iter()
            .any(|r| r.id == id && !r.optional && self.allows(r.scope, r.goals))
    }

    pub fn validate(&self, format: &str) -> anyhow::Result<()> {
        anyhow::ensure!(
            self.dead_names.is_default()
                || (format == "xlsx"
                    && self.allows(rules::DEAD_NAMES.scope, rules::DEAD_NAMES.goals)),
            "--dead-names requires XLSX optimize with startup or size"
        );
        anyhow::ensure!(
            self.goals.contains(&Goal::Recovery),
            "goals must include recovery"
        );
        Ok(())
    }
}

/// One definition per rule. Goals describe expected benefits, never measurements.
pub(crate) mod rules {
    use super::{
        Goal::{self, *},
        Scope::{self, *},
    };
    use crate::rule_scores as scores;

    #[derive(Clone, Copy, serde::Serialize)]
    pub struct Rule {
        pub id: &'static str,
        pub scope: Scope,
        pub goals: &'static [Goal],
        pub optional: bool,
    }

    const fn rule(id: &'static str, scope: Scope, goals: &'static [Goal]) -> Rule {
        Rule {
            id,
            scope,
            goals,
            optional: false,
        }
    }

    pub const NAME_REF: Rule = rule("name-ref", Repair, &[Recovery]);
    pub const FORMULA: Rule = rule("formula", Repair, &[Recovery]);
    pub const COPIES: Rule = rule("copies", Repair, &[Recovery]);
    pub const LINK_TITLE: Rule = rule("link-title", Repair, &[Recovery]);
    pub const CONTROL: Rule = rule("control", Repair, &[Recovery]);
    pub const QUERY_RANGE: Rule = rule("query-range", Repair, &[Recovery]);
    pub const SST_RUNS: Rule = rule("sst-runs", Repair, &[Recovery]);
    pub const REBUILD_BIFF: Rule = rule("rebuild-biff", Repair, &[Recovery]);
    pub const NORMAL: Rule = rule("normal", Repair, &[Style]);
    const fn optimization(id: &'static str, goals: &'static [Goal], score: f64) -> Rule {
        Rule {
            optional: score <= 50.0,
            ..rule(id, Optimize, goals)
        }
    }

    pub const DEAD_NAMES: Rule = optimization("dead-names", &[Startup, Size], scores::DEAD_NAMES);
    pub const UNUSED_NAMES: Rule = optimization("unused-names", &[Startup], scores::UNUSED_NAMES);
    pub const COMPACT_LINKS: Rule =
        optimization("compact-links", &[Startup, Size], scores::COMPACT_LINKS);
    pub const NORMAL_VIEW: Rule = optimization("normal-view", &[Startup], scores::NORMAL_VIEW);
    pub const BLANK_STYLES: Rule = optimization(
        "blank-styles",
        &[Startup, Runtime, Size],
        scores::BLANK_STYLES,
    );
    pub const OPTIMIZATIONS: [Rule; 5] = [
        DEAD_NAMES,
        UNUSED_NAMES,
        COMPACT_LINKS,
        NORMAL_VIEW,
        BLANK_STYLES,
    ];

    #[test]
    fn threshold_is_strict_and_uses_unrounded_scores() {
        assert!(optimization("test", &[Startup], -1.0).optional);
        assert!(optimization("test", &[Startup], 50.0).optional);
        assert!(!optimization("test", &[Startup], 50.001).optional);
    }
}
