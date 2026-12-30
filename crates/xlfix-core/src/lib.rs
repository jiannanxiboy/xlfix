use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use std::io::{BufWriter, Read, Seek, SeekFrom, Write};

// Optional checkpoints on the session thread. They do not create CLI events
// or change the stable client progress stream.
macro_rules! web_step {
    ($step:ident) => {
        #[cfg(any(target_arch = "wasm32", feature = "client-diagnostics"))]
        $crate::client::trace::begin($crate::client::trace::Step::$step)
    };
}

pub mod client;
pub mod platform;
mod selection;
use platform::{File, Platform};
pub use selection::{Options, Scan, Selection};

pub fn rule_catalog() -> impl Iterator<Item = policy::rules::Rule> {
    use rules::*;
    [
        NAME_REF,
        FORMULA,
        COPIES,
        LINK_TITLE,
        CONTROL,
        QUERY_RANGE,
        SST_RUNS,
        REBUILD_BIFF,
        NORMAL,
    ]
    .into_iter()
    .chain(OPTIMIZATIONS)
}
mod biff;
mod policy;
mod progress;
mod rule_scores;
mod xml;

use policy::rules;
pub use policy::{DeadNames, Goal, Policy, Scope};

#[derive(Debug, Serialize, Deserialize, PartialEq, Eq, Clone, Hash)]
pub struct Finding {
    pub rule: String,
    pub scope: Scope,
    #[serde(deserialize_with = "crate::policy::saved_goals")]
    pub goals: Vec<Goal>,
    pub object: String,
    pub count: usize,
    pub effect: String,
}
#[derive(Debug, Serialize)]
pub struct Diagnosis {
    pub blake3: String,
    pub format: String,
    pub findings: Vec<Finding>,
    /// Opt-in candidates. Never included by plan().
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub optional: Vec<Finding>,
    pub metrics: std::collections::BTreeMap<String, usize>,
}
impl Diagnosis {
    fn add(&mut self, rule: rules::Rule, path: &str, count: usize, effect: &str) {
        if count == 0 {
            return;
        }
        self.record(
            rule,
            Finding {
                rule: rule.id.into(),
                scope: rule.scope,
                goals: rule.goals.into(),
                object: path.into(),
                count,
                effect: effect.into(),
            },
        )
    }
    fn record(&mut self, rule: rules::Rule, finding: Finding) {
        if rule.optional {
            self.optional.push(finding);
        } else {
            self.findings.push(finding);
        }
    }
    pub fn plan(&self, policy: impl Into<Policy>) -> Plan {
        self.plan_with(policy, |_| false)
    }
    /// Opt-in actions must meet both scope and goal constraints as well.
    pub fn plan_with(&self, policy: impl Into<Policy>, include: impl Fn(&Finding) -> bool) -> Plan {
        let policy = policy.into();
        let eligible = |f: &&Finding| policy.allows(f.scope, &f.goals);
        let candidate = |f: &Finding| {
            if f.rule == rules::DEAD_NAMES.id && policy.dead_names != DeadNames::Default {
                None // An explicit extended mode replaces the regular candidate below.
            } else if f.rule == rules::UNUSED_NAMES.id {
                xml::unused_finding(&self.metrics, policy.dead_names)
            } else {
                Some(f.clone())
            }
        };
        let mut actions: Vec<_> = self
            .findings
            .iter()
            .filter(eligible)
            .filter_map(candidate)
            .collect();
        if policy.dead_names != DeadNames::Default
            && let Some(f) = xml::dead_finding(&self.metrics, policy.dead_names)
            && policy.allows(f.scope, &f.goals)
        {
            actions.push(f);
        }
        actions.extend(
            self.optional
                .iter()
                .filter(eligible)
                .filter_map(candidate)
                .filter(|f| include(f)),
        );
        Plan {
            blake3: self.blake3.clone(),
            policy,
            actions,
        }
    }
}
#[derive(Debug, Serialize, Deserialize, PartialEq, Eq, Clone)]
#[serde(deny_unknown_fields)]
pub struct Plan {
    pub blake3: String,
    pub policy: Policy,
    pub actions: Vec<Finding>,
}
impl Plan {
    fn has(&self, rule: rules::Rule, path: &str) -> bool {
        self.actions
            .iter()
            .any(|a| a.rule == rule.id && a.object == path)
    }
}
/// The actions that actually reached the output, including any file-size fallback.
/// The requested plan is never mutated, even when the entire input is retained.
#[derive(Debug, Serialize)]
pub struct Execution {
    pub applied: Plan,
    pub size_fallback: bool,
    pub input_bytes: u64,
    pub output_bytes: u64,
}

#[derive(Serialize)]
pub struct Event<'a> {
    pub stage: &'a str,
    pub object: &'a str,
    pub completed: u64,
    pub total: u64,
    pub unit: &'a str,
    /// Elapsed wait for a blocking operation. Does not imply partial completion.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub wait_ms: Option<u64>,
}
pub type Sink<'a> = dyn Fn(&Event) + 'a;
pub fn emit(s: &Sink, stage: &str, object: &str, completed: u64, total: u64, unit: &str) {
    s(&Event {
        stage,
        object,
        completed,
        total,
        unit,
        wait_ms: None,
    })
}
pub struct Analysis<P: Platform> {
    platform: std::marker::PhantomData<P>,
    pub report: Diagnosis,
    through: Scope,
    file: File,
    data: Data,
}
enum Data {
    Xls(biff::Book),
    Xlsx(Box<xml::Book>),
}
fn fingerprint(f: &mut File, stage: &str, s: &Sink) -> Result<String> {
    f.rewind()?;
    let mut h = blake3::Hasher::new();
    let mut buf = vec![0; 2 << 20];
    let mut pos = 0;
    let size = f.size()?;
    emit(s, stage, "input", 0, size, "bytes");
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        f.update_hash(&mut h, &buf[..n], size);
        pos += n as u64;
        emit(s, stage, "input", pos, size, "bytes")
    }
    f.rewind()?;
    Ok(h.finalize().to_hex().to_string())
}
pub fn analyze<P: Platform>(mut file: File, mode: Scan, s: &Sink) -> Result<Analysis<P>> {
    let scope = mode.scope;
    let mut report = Diagnosis {
        blake3: fingerprint(&mut file, "hash", s)?,
        format: String::new(),
        findings: vec![],
        optional: vec![],
        metrics: Default::default(),
    };
    let mut sig = [0; 4];
    file.read_exact(&mut sig)?;
    file.rewind()?;
    let data = match &sig {
        b"PK\x03\x04" => {
            report.format = "xlsx".into();
            Data::Xlsx(Box::new(xml::scan(&mut file, &mut report, scope, mode, s)?))
        }
        b"\xd0\xcf\x11\xe0" => {
            report.format = "xls".into();
            Data::Xls(biff::scan(&mut file, &mut report, scope, s)?)
        }
        _ => anyhow::bail!("expected XLS or XLSX"),
    };
    emit(s, "diagnosed", &report.format, 1, 1, "files");
    Ok(Analysis {
        platform: std::marker::PhantomData,
        report,
        through: scope,
        file,
        data,
    })
}
impl<P: Platform> Analysis<P> {
    pub fn execute(self, p: &Plan, out: &P::Destination, s: &Sink) -> Result<()> {
        self.execute_with_report(p, out, s).map(drop)
    }

    pub fn execute_with_report(
        self,
        p: &Plan,
        out: &P::Destination,
        s: &Sink,
    ) -> Result<Execution> {
        self.execute_staged(p, out, s, || {})
    }

    fn execute_staged(
        mut self,
        p: &Plan,
        out: &P::Destination,
        s: &Sink,
        writing: impl FnOnce(),
    ) -> Result<Execution> {
        ensure!(
            p.policy.scope <= self.through,
            "plan exceeds diagnosis scope"
        );
        p.policy.validate(&self.report.format)?;
        ensure!(p.blake3 == self.report.blake3, "plan input mismatch");
        let eligible = self.report.plan_with(p.policy.clone(), |_| true);
        let mut allowed: std::collections::HashSet<_> = eligible.actions.iter().collect();
        for a in &p.actions {
            ensure!(allowed.remove(a), "invalid or duplicate action {}", a.rule);
        }
        let object = P::check(out, &self.report.format)?;
        ensure!(
            fingerprint(&mut self.file, "recheck", s)? == p.blake3,
            client::Code::InputChanged.at(client::Stage::Recheck)
        );
        let mut result = Execution {
            applied: p.clone(),
            size_fallback: false,
            input_bytes: self.file.size()?,
            output_bytes: 0,
        };
        writing();
        let mut tmp = P::stage(out)?;
        let f = &mut tmp;
        if p.actions.is_empty() {
            web_step!(Copy);
            progress::copy(&mut self.file, f, result.input_bytes, "input", s)?;
        } else {
            match self.data {
                Data::Xls(b) => b.write(&mut self.file, f, p, s)?,
                Data::Xlsx(b) => {
                    let mut w = BufWriter::with_capacity(1 << 20, &mut *f);
                    b.write(&mut self.file, &mut w, p, s)?;
                    w.flush()?;
                }
            }
        }
        // Check the sealed archive including its central directory. A plan
        // selected under optimize can still contain necessary repairs.
        let repair = p.actions.iter().any(|a| a.scope == Scope::Repair);
        result.output_bytes = f.seek(SeekFrom::End(0))?;
        let grew = result.output_bytes > result.input_bytes;
        if grew && !repair {
            web_step!(SizeFallback);
            emit(s, "size-fallback", &object, 1, 1, "files");
            self.file.rewind()?;
            f.rewind()?;
            P::truncate(f)?;
            progress::copy(&mut self.file, f, result.input_bytes, "input", s)?;
            result.size_fallback = true;
            result.applied.actions.clear();
            result.output_bytes = f.seek(SeekFrom::End(0))?;
            ensure!(
                result.output_bytes == result.input_bytes,
                "incomplete size fallback"
            );
        } else if grew {
            emit(s, "repair-growth", &object, 1, 1, "files");
        }
        P::publish(tmp, out, &object, s)?;
        emit(s, "done", &object, 1, 1, "files");
        Ok(result)
    }
}
