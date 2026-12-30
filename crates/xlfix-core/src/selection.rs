//! One set of scan gates for preview, direct execution and replay.
use crate::{DeadNames, Diagnosis, Goal, Plan, Policy, Scope, rules};
use anyhow::{Result, ensure};
use serde::Deserialize;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Options {
    pub scope: Scope,
    pub goals: Option<Vec<Goal>>,
    #[serde(default)]
    pub include: Vec<String>,
    pub dead_names: Option<DeadNames>,
}

pub struct Selection {
    policy: Policy,
    include: Vec<String>,
    replay: Option<Plan>,
}

impl Options {
    pub fn select(self) -> Result<Selection> {
        let mut policy = match self.goals {
            Some(goals) => Policy::new(self.scope, goals),
            None => Policy::from(self.scope),
        };
        let mut include = self.include;
        if let Some(mode) = self.dead_names {
            policy.dead_names = mode;
            include.push(rules::DEAD_NAMES.id.into());
        }
        for id in &include {
            ensure!(
                policy.allows_optional(id) || policy.default_optimization(id),
                "unknown optimization or incompatible scope/goals: {id}"
            );
        }
        Ok(Selection {
            policy,
            include,
            replay: None,
        })
    }
}

impl Selection {
    pub fn replay(plan: Plan) -> Self {
        Self {
            policy: plan.policy.clone(),
            include: Vec::new(),
            replay: Some(plan),
        }
    }

    pub fn scan(&self, execute: bool) -> Scan {
        let selected = |id: &str| match &self.replay {
            Some(p) => p.actions.iter().any(|a| a.rule == id),
            None => self.policy.default_optimization(id) || self.include.iter().any(|r| r == id),
        };
        let extended = self.policy.dead_names != DeadNames::Default;
        let blanks = selected(rules::BLANK_STYLES.id);
        let scope = self.policy.scope;
        if extended || selected(rules::DEAD_NAMES.id) || selected(rules::UNUSED_NAMES.id) {
            Scan::select(scope, execute && blanks, |id| {
                if id == rules::DEAD_NAMES.id {
                    extended
                } else {
                    selected(id)
                }
            })
        } else {
            Scan::without_names(scope, blanks, execute && blanks)
        }
    }

    pub fn plan(self, report: &Diagnosis) -> Result<Plan> {
        self.policy.validate(&report.format)?;
        ensure!(
            report.format == "xlsx"
                || !self
                    .include
                    .iter()
                    .any(|id| id == rules::UNUSED_NAMES.id || id == rules::DEAD_NAMES.id),
            "name optimizations require XLSX"
        );
        Ok(self
            .replay
            .unwrap_or_else(|| report.plan_with(self.policy, |f| self.include.contains(&f.rule))))
    }
}

pub struct Scan {
    pub(crate) scope: Scope,
    pub(crate) name_details: bool,
    pub(crate) prepare: bool,
    pub(crate) blanks: bool,
    pub(crate) extended_dead: bool,
    pub(crate) unused_names: bool,
}

impl Scan {
    pub fn complete(prepare: bool) -> Self {
        Self::select(Scope::Optimize, prepare, |_| true)
    }

    pub fn select(scope: Scope, prepare: bool, requested: impl Fn(&str) -> bool) -> Self {
        let enabled = |r: rules::Rule| scope >= r.scope && requested(r.id);
        Self {
            scope,
            name_details: true,
            prepare,
            blanks: enabled(rules::BLANK_STYLES),
            extended_dead: enabled(rules::DEAD_NAMES),
            unused_names: enabled(rules::UNUSED_NAMES),
        }
    }

    pub fn without_names(scope: Scope, blanks: bool, prepare: bool) -> Self {
        Self {
            scope,
            name_details: false,
            prepare,
            blanks: blanks && scope >= rules::BLANK_STYLES.scope,
            extended_dead: false,
            unused_names: false,
        }
    }
}
