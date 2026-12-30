use super::{Code, ENGINE_VERSION, PROTOCOL_VERSION, Result, Stage};
use crate::{Diagnosis, Execution, Finding, Goal, Plan, Policy, Scope, rules};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};

#[derive(Debug, Serialize, Deserialize, PartialEq, Eq, Clone, Copy)]
#[serde(rename_all = "snake_case")]
pub enum Risk {
    Low,
    Review,
    Lossy,
}

#[derive(Serialize)]
pub struct Rule {
    #[serde(flatten)]
    pub rule: rules::Rule,
    pub format: &'static str,
    pub granularity: &'static str,
    pub risk: Risk,
    pub requires_confirmation: bool,
}

impl From<rules::Rule> for Rule {
    fn from(rule: rules::Rule) -> Self {
        let (format, granularity, risk) = match rule.id {
            "rebuild-biff" => ("xls", "workbook", Risk::Lossy),
            "sst-runs" => ("xls", "workbook", Risk::Review),
            "normal-view" => ("xls", "sheet", Risk::Review),
            "control" => ("xlsx", "sheet", Risk::Lossy),
            "dead-names" | "unused-names" => ("xlsx", "workbook", Risk::Lossy),
            "blank-styles" | "formula" => ("xlsx", "sheet", Risk::Review),
            "copies" => ("xlsx", "sheet", Risk::Low),
            "compact-links" | "link-title" => ("xlsx", "part", Risk::Review),
            "normal" => ("xlsx", "workbook", Risk::Low),
            "query-range" | "name-ref" => ("xlsx", "workbook", Risk::Review),
            _ => unreachable!("missing rule metadata"),
        };
        Self {
            rule,
            format,
            granularity,
            risk,
            requires_confirmation: risk == Risk::Lossy,
        }
    }
}

#[derive(Debug, Serialize, Deserialize, Clone, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Action {
    pub id: String,
    pub rule: String,
    pub object: String,
    pub count: usize,
    pub scope: Scope,
    #[serde(deserialize_with = "crate::policy::saved_goals")]
    pub goals: Vec<Goal>,
    pub effect: String,
    pub risk: Risk,
    pub requires_confirmation: bool,
}

impl Action {
    fn new(plan: &Plan, f: &Finding) -> Self {
        let meta = Rule::from(
            crate::rule_catalog()
                .find(|r| r.id == f.rule)
                .expect("engine rule"),
        );
        // Length prefixes make object names unambiguous. Localized prose is never an identifier.
        let mut h = blake3::Hasher::new();
        h.update(b"xlfix/action/0.2");
        for part in [&plan.blake3, &f.rule, &f.object] {
            h.update(&(part.len() as u64).to_le_bytes());
            h.update(part.as_bytes());
        }
        h.update(&(f.count as u64).to_le_bytes());
        if matches!(f.rule.as_str(), "dead-names" | "unused-names") {
            h.update(&[u8::from(plan.policy.dead_names.singles())]);
        }
        Self {
            id: format!("act_{}", h.finalize().to_hex()),
            rule: f.rule.clone(),
            object: f.object.clone(),
            count: f.count,
            scope: f.scope,
            goals: f.goals.clone(),
            effect: f.effect.clone(),
            risk: meta.risk,
            requires_confirmation: meta.requires_confirmation,
        }
    }
}

#[derive(Debug, Serialize, Deserialize, Clone)]
#[serde(deny_unknown_fields)]
pub struct ClientPlan {
    pub protocol_version: String,
    pub engine_version: String,
    pub blake3: String,
    pub policy: Policy,
    pub actions: Vec<Action>,
}
impl From<&Plan> for ClientPlan {
    fn from(p: &Plan) -> Self {
        Self {
            protocol_version: PROTOCOL_VERSION.into(),
            engine_version: ENGINE_VERSION.into(),
            blake3: p.blake3.clone(),
            policy: p.policy.clone(),
            actions: p.actions.iter().map(|f| Action::new(p, f)).collect(),
        }
    }
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(untagged)]
pub enum SubmittedPlan {
    Client(ClientPlan),
    Legacy(Plan),
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ExecuteRequest {
    pub protocol_version: String,
    pub plan: SubmittedPlan,
    #[serde(default)]
    pub confirmed_action_ids: Vec<String>,
}

pub(super) struct Checked {
    pub plan: Plan,
    pub partial: bool,
}

impl ExecuteRequest {
    // Always reconstruct candidates from the live diagnosis, including for imported v0.1 plans.
    pub(super) fn validate(self, d: &Diagnosis) -> Result<Checked> {
        let invalid = Code::InvalidPlan.at(Stage::Validate);
        let protocol = Code::Protocol.at(Stage::Validate);
        if self.protocol_version != PROTOCOL_VERSION {
            return Err(protocol);
        }
        let (hash, policy) = match &self.plan {
            SubmittedPlan::Client(p) => {
                if p.protocol_version != PROTOCOL_VERSION || p.engine_version != ENGINE_VERSION {
                    return Err(protocol);
                }
                (&p.blake3, &p.policy)
            }
            SubmittedPlan::Legacy(p) => (&p.blake3, &p.policy),
        };
        if *hash != d.blake3 {
            return Err(Code::InputChanged.at(Stage::Validate));
        }
        policy.validate(&d.format).map_err(|_| invalid)?;
        let eligible = d.plan_with(policy.clone(), |_| true);
        let mut candidates = HashMap::new();
        for f in &eligible.actions {
            let a = Action::new(&eligible, f);
            if candidates.insert(a.id.clone(), (a, f)).is_some() {
                return Err(invalid);
            }
        }
        let mut required = HashSet::new();
        let mut seen = HashSet::new();
        let mut actions = Vec::new();
        let mut accept = |a: &Action, original: Option<&Finding>| -> Result<()> {
            if !seen.insert(a.id.clone()) {
                return Err(Code::DuplicateAction.at(Stage::Validate));
            }
            let (expected, f) = candidates.get(&a.id).ok_or(invalid)?;
            if let Some(legacy) = original {
                if legacy != *f {
                    return Err(invalid);
                }
            } else {
                let mut canonical = a.clone();
                canonical.effect.clone_from(&expected.effect);
                if canonical != *expected {
                    return Err(invalid);
                }
            }
            if expected.requires_confirmation {
                required.insert(expected.id.clone());
            }
            actions.push((*f).clone());
            Ok(())
        };
        match self.plan {
            SubmittedPlan::Client(p) => {
                for a in &p.actions {
                    accept(a, None)?;
                }
            }
            SubmittedPlan::Legacy(p) => {
                for f in &p.actions {
                    if !crate::rule_catalog().any(|r| r.id == f.rule) {
                        return Err(invalid);
                    }
                    accept(&Action::new(&eligible, f), Some(f))?;
                }
            }
        }
        for id in self.confirmed_action_ids {
            if !required.remove(&id) {
                return Err(invalid);
            }
        }
        if !required.is_empty() {
            return Err(Code::ConfirmationRequired.at(Stage::Validate));
        }
        let included: HashSet<_> = actions.iter().map(|a| a.rule.as_str()).collect();
        let partial = !actions.is_empty()
            && d.plan_with(eligible.policy.clone(), |f| {
                included.contains(f.rule.as_str())
            })
            .actions
            .iter()
            .any(|f| !seen.contains(&Action::new(&eligible, f).id));
        Ok(Checked {
            plan: Plan {
                actions,
                ..eligible
            },
            partial,
        })
    }
}

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    NoFindings,
    NotExecuted,
    Applied,
    Partial,
    SizeFallback,
    RepairGrowth,
}

#[derive(Debug, Serialize)]
pub struct Outcome {
    pub protocol_version: &'static str,
    pub engine_version: &'static str,
    pub status: Status,
    pub applied: ClientPlan,
    pub input_bytes: u64,
    pub output_bytes: u64,
    pub partial: bool,
    pub size_fallback: bool,
    pub repair_growth: bool,
    pub copied_original: bool,
}
impl Outcome {
    pub(super) fn new(e: Execution, findings: bool, partial: bool) -> Self {
        let copied_original = e.applied.actions.is_empty();
        let partial = partial && !copied_original;
        let repair_growth = e.output_bytes > e.input_bytes;
        let status = if e.size_fallback {
            Status::SizeFallback
        } else if copied_original && !findings {
            Status::NoFindings
        } else if copied_original {
            Status::NotExecuted
        } else if repair_growth {
            Status::RepairGrowth
        } else if partial {
            Status::Partial
        } else {
            Status::Applied
        };
        Self {
            protocol_version: PROTOCOL_VERSION,
            engine_version: ENGINE_VERSION,
            status,
            applied: ClientPlan::from(&e.applied),
            input_bytes: e.input_bytes,
            output_bytes: e.output_bytes,
            partial,
            size_fallback: e.size_fallback,
            repair_growth,
            copied_original,
        }
    }
}
