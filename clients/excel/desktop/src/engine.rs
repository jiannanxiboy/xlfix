//! Native implementation of the same inspect / preview / execute contract as
//! the browser SDK. File handles and authoritative plans stay on this side.
use crate::storage::{Control, Desktop, Destination, Source};
use serde::Serialize;
use serde_json::value::{RawValue, to_raw_value};
use std::{collections::HashSet, path::PathBuf};
use xlfix_native::{
    DeadNames, Options,
    client::{
        self, ClientPlan, Code, ExecuteRequest, Outcome, PROTOCOL_VERSION, PreviewRequest, Session,
        Stage, SubmittedPlan, performance::Profile,
    },
};

pub type Payload = Box<RawValue>;

#[derive(Serialize)]
struct Analysis<'a> {
    #[serde(flatten)]
    inspection: client::Inspection<'a>,
    performance: Profile,
}

pub struct Book {
    session: Session<Desktop>,
    source: Source,
    regular: ClientPlan,
    single: Option<ClientPlan>,
}

impl Book {
    pub fn inspect(
        path: PathBuf,
        expected_bytes: u64,
        control: Control,
        sink: &client::Listener,
    ) -> client::Result<(Self, Payload)> {
        let (source, (session, performance)) = Source::open(path, control, |file, ext| {
            Session::open_with_performance(file, ext, sink)
        })?;
        if source.size() != expected_bytes {
            return Err(Code::InputChanged.at(Stage::Inspect));
        }
        let data = Analysis {
            inspection: session.inspect()?,
            performance,
        };
        let payload = to_raw_value(&data).map_err(|_| Code::Capacity.at(Stage::Inspect))?;
        let regular = data.inspection.optimize;
        Ok((
            Self {
                session,
                source,
                regular,
                single: None,
            },
            payload,
        ))
    }

    pub fn preview(&mut self, options: Options) -> client::Result<Payload> {
        let plan = self.session.preview(PreviewRequest {
            protocol_version: PROTOCOL_VERSION.into(),
            options,
        })?;
        let payload = to_raw_value(&plan).map_err(|_| Code::Capacity.at(Stage::Preview))?;
        if plan.policy.dead_names == DeadNames::Single {
            self.single = Some(plan);
        } else {
            self.regular = plan;
            self.single = None;
        }
        Ok(payload)
    }

    // Reject stale, forged or duplicate IDs before even opening a save dialog.
    // Session::execute then independently validates the complete canonical plan.
    pub fn selection(
        &self,
        singles: bool,
        selected: &[String],
        confirmed: Vec<String>,
    ) -> client::Result<ExecuteRequest> {
        let invalid = Code::InvalidPlan.at(Stage::Validate);
        let base = if singles {
            self.single.as_ref().ok_or(invalid)?
        } else {
            &self.regular
        };
        let mut wanted: HashSet<_> = selected.iter().collect();
        if wanted.len() != selected.len() {
            return Err(Code::DuplicateAction.at(Stage::Validate));
        }
        let actions: Vec<_> = base
            .actions
            .iter()
            .filter(|a| wanted.remove(&a.id))
            .cloned()
            .collect();
        if !wanted.is_empty() {
            return Err(invalid);
        }
        let mut required: HashSet<_> = actions
            .iter()
            .filter(|a| a.requires_confirmation)
            .map(|a| &a.id)
            .collect();
        if confirmed.iter().any(|id| !required.remove(id)) {
            return Err(invalid);
        }
        if !required.is_empty() {
            return Err(Code::ConfirmationRequired.at(Stage::Validate));
        }
        let plan = ClientPlan {
            protocol_version: base.protocol_version.clone(),
            engine_version: base.engine_version.clone(),
            blake3: base.blake3.clone(),
            policy: base.policy.clone(),
            actions,
        };
        Ok(ExecuteRequest {
            protocol_version: PROTOCOL_VERSION.into(),
            plan: SubmittedPlan::Client(plan),
            confirmed_action_ids: confirmed,
        })
    }

    pub fn execute(
        mut self,
        request: ExecuteRequest,
        path: PathBuf,
        sink: &client::Listener,
    ) -> client::Result<Outcome> {
        let dest = Destination {
            path,
            source: self.source,
        };
        self.session.execute(request, &dest, sink)
    }
}
