//! Versioned, platform-independent contract. The v0.1 path and CLI APIs stay separate.
mod error;
mod guard;
#[cfg(any(target_arch = "wasm32", feature = "client-diagnostics", test))]
pub mod performance;
mod plan;
mod progress;
#[cfg(any(target_arch = "wasm32", feature = "client-diagnostics", test))]
pub mod trace;

use crate::{
    Analysis, Diagnosis, Options, Scan, Scope,
    platform::{File, Platform},
};
pub use error::{Code, Failure, Recovery, Result};
pub use plan::{Action, ClientPlan, ExecuteRequest, Outcome, Risk, Rule, Status, SubmittedPlan};
use progress::Tracker;
pub use progress::{Listener, Progress, Stage};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub const PROTOCOL_VERSION: &str = "0.2";
pub const ENGINE_VERSION: &str = env!("CARGO_PKG_VERSION");
pub const REQUEST_BYTES: usize = 8 << 20;

#[derive(Clone, Copy, Serialize)]
pub struct Limits {
    pub input_bytes: u64,
    pub request_bytes: usize,
    pub parts: usize,
    pub directory_bytes: u64,
    pub expanded_bytes: u64,
    pub part_bytes: u64,
    pub xml_bytes: u64,
    pub workbook_depth: usize,
    pub metadata_bytes: u64,
    pub ratio: u64,
    pub staging_bytes: Option<u64>,
    pub wasm_bytes: Option<u64>,
}

#[derive(Serialize)]
pub struct Capabilities {
    pub protocol_version: &'static str,
    pub engine_version: &'static str,
    pub platform: &'static str,
    pub formats: [&'static str; 2],
    pub offline: bool,
    pub workers: usize,
    pub publication: &'static str,
    pub durable_sync: bool,
    pub cancellation: &'static str,
    pub limits: Limits,
    pub rules: Vec<Rule>,
    pub scopes: [Scope; 2],
    pub goals: [crate::Goal; 5],
    pub accepts_v01_plans: bool,
}

pub fn capabilities() -> Capabilities {
    let web = cfg!(target_arch = "wasm32");
    Capabilities {
        protocol_version: PROTOCOL_VERSION,
        engine_version: ENGINE_VERSION,
        platform: if web { "wasm32-wasip1" } else { "native" },
        formats: ["xlsx", "xls"],
        offline: true,
        workers: if web {
            1
        } else {
            std::thread::available_parallelism()
                .map_or(1, usize::from)
                .min(4)
        },
        publication: if web { "blob" } else { "new_file" },
        durable_sync: !web,
        cancellation: if web { "terminate_worker" } else { "none" },
        limits: Limits {
            input_bytes: 1 << 30,
            request_bytes: REQUEST_BYTES,
            parts: 4096,
            directory_bytes: 8 << 20,
            expanded_bytes: 2 << 30,
            part_bytes: 1 << 30,
            xml_bytes: 16 << 20,
            workbook_depth: 256,
            metadata_bytes: 2 << 20,
            ratio: 256,
            staging_bytes: web.then_some(192 << 20),
            wasm_bytes: web.then_some(256 << 20),
        },
        rules: crate::rule_catalog().map(Rule::from).collect(),
        scopes: [Scope::Repair, Scope::Optimize],
        goals: crate::Goal::ALL,
        accepts_v01_plans: true,
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PreviewRequest {
    pub protocol_version: String,
    pub options: Options,
}

#[derive(Serialize)]
pub struct ObjectInfo {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub blank_range: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub formats_reset: Option<usize>,
}

/// Presentation only. Never part of a submitted plan, action identity or confirmation.
pub type Display = BTreeMap<String, ObjectInfo>;

pub(crate) fn label(s: String) -> Option<String> {
    (!s.trim().is_empty()
        && s.len() <= 1024
        && !s.chars().any(|c| {
            c.is_control() || matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
        }))
    .then_some(s)
}

#[derive(Serialize)]
pub struct Inspection<'a> {
    pub protocol_version: &'static str,
    pub engine_version: &'static str,
    pub report: &'a Diagnosis,
    pub display: &'a Display,
    pub repair: ClientPlan,
    pub optimize: ClientPlan,
}

pub struct Session<P: Platform> {
    inner: Option<Analysis<P>>,
    display: Display,
}

impl<P: Platform> Session<P> {
    pub fn open(file: File, extension: &str, sink: &Listener) -> Result<Self> {
        Self::open_observed(file, extension, sink, &mut ())
    }

    /// Opt-in companion to inspection, discarded by the worker after delivery.
    /// Neither the session nor its plans depend on worksheet observations.
    #[cfg(any(target_arch = "wasm32", feature = "client-diagnostics", test))]
    pub fn open_with_performance(
        file: File,
        extension: &str,
        sink: &Listener,
    ) -> Result<(Self, performance::Profile)> {
        let mut collector = performance::Collector::default();
        let session = Self::open_observed(file, extension, sink, &mut collector)?;
        let links = match &session.analysis()?.data {
            crate::Data::Xlsx(book) => book.link_totals,
            crate::Data::Xls(_) => (0, 0),
        };
        Ok((session, collector.finish(links)))
    }

    fn open_observed(
        mut file: File,
        extension: &str,
        sink: &Listener,
        observer: &mut impl guard::Observer,
    ) -> Result<Self> {
        let progress = Tracker::new(sink, Stage::Inspect);
        let events = |e: &crate::Event| progress.event(e);
        guard::inspect(
            &mut file,
            extension,
            &capabilities().limits,
            &events,
            observer,
        )?;
        let mut a = crate::analyze(file, Scan::complete(true), &events).map_err(|e| {
            if let Some(failure) = e.downcast_ref::<Failure>() {
                return *failure;
            }
            if progress.stage.get() == Stage::Hash {
                Code::Read.at(Stage::Hash)
            } else {
                Code::Corrupt.at(Stage::Analyze)
            }
        })?;
        web_step!(Display);
        let display = match &a.data {
            crate::Data::Xlsx(book) => book.display(&mut a.file, &a.report),
            crate::Data::Xls(book) => book.display(),
        };
        Ok(Self {
            inner: Some(a),
            display,
        })
    }

    fn analysis(&self) -> Result<&Analysis<P>> {
        self.inner
            .as_ref()
            .ok_or(Code::InvalidState.at(Stage::Validate))
    }

    pub fn inspect(&self) -> Result<Inspection<'_>> {
        web_step!(Plans);
        let report = &self.analysis()?.report;
        Ok(Inspection {
            protocol_version: PROTOCOL_VERSION,
            engine_version: ENGINE_VERSION,
            report,
            display: &self.display,
            repair: ClientPlan::from(&report.plan(Scope::Repair)),
            optimize: ClientPlan::from(&report.plan(Scope::Optimize)),
        })
    }

    pub fn preview(&self, request: PreviewRequest) -> Result<ClientPlan> {
        if request.protocol_version != PROTOCOL_VERSION {
            return Err(Code::Protocol.at(Stage::Preview));
        }
        let d = &self.analysis()?.report;
        if request.options.include.iter().any(|id| {
            !crate::rule_catalog().any(|rule| rule.id == id && Rule::from(rule).format == d.format)
        }) {
            return Err(Code::Selection.at(Stage::Preview));
        }
        let plan = request
            .options
            .select()
            .and_then(|selection| selection.plan(d))
            .map_err(|_| Code::Selection.at(Stage::Preview))?;
        Ok(ClientPlan::from(&plan))
    }

    pub fn execute(
        &mut self,
        request: ExecuteRequest,
        dest: &P::Destination,
        sink: &Listener,
    ) -> Result<Outcome> {
        let report = &self.analysis()?.report;
        let progress = Tracker::new(sink, Stage::Validate);
        let events = |e: &crate::Event| progress.event(e);
        crate::emit(&events, "validate", "", 0, 1, "files");
        let checked = request.validate(report)?;
        let findings = !report.findings.is_empty() || !report.optional.is_empty();
        P::check_client(dest, &report.format)?;
        let a = self
            .inner
            .take()
            .ok_or(Code::InvalidState.at(Stage::Validate))?;
        let result = a
            .execute_staged(&checked.plan, dest, &events, || {
                web_step!(Write);
                crate::emit(&events, "write", "", 0, 1, "files")
            })
            .map_err(|err| {
                if let Some(failure) = err.downcast_ref::<Failure>() {
                    return *failure;
                }
                match progress.stage.get() {
                    Stage::Validate => Code::InvalidPlan.at(Stage::Validate),
                    Stage::Recheck => Code::Read.at(Stage::Recheck),
                    Stage::Sync => Code::Write.at(Stage::Sync),
                    Stage::Publish => Code::Publish.at(Stage::Publish),
                    _ => Code::Write.at(Stage::Write),
                }
            })?;
        Ok(Outcome::new(result, findings, checked.partial))
    }
}
