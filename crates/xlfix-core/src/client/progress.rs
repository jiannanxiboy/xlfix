use super::{ENGINE_VERSION, PROTOCOL_VERSION};
use crate::Event;
use serde::Serialize;
use std::{
    cell::Cell,
    time::{Duration, Instant},
};

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
pub enum Stage {
    Inspect,
    Hash,
    Analyze,
    Ready,
    Preview,
    Validate,
    Recheck,
    Write,
    Sync,
    Publish,
    Done,
}

#[derive(Debug, Serialize)]
pub struct Progress {
    pub protocol_version: &'static str,
    pub engine_version: &'static str,
    pub stage: Stage,
    pub completed: Option<u64>,
    pub total: Option<u64>,
    pub unit: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub wait_ms: Option<u64>,
}

pub type Listener<'a> = dyn Fn(&Progress) + 'a;

// Different ZIP parts have unrelated totals. Never add compressed and expanded bytes.
pub(super) struct Tracker<'a> {
    sink: &'a Listener<'a>,
    pub stage: Cell<Stage>,
    last: Cell<Option<Instant>>,
}

impl<'a> Tracker<'a> {
    pub fn new(sink: &'a Listener, stage: Stage) -> Self {
        Self {
            sink,
            stage: Cell::new(stage),
            last: Cell::new(None),
        }
    }
    pub fn event(&self, e: &Event) {
        #[cfg(any(target_arch = "wasm32", feature = "client-diagnostics"))]
        super::trace::observe(e.stage, e.completed, e.total);
        use Stage::*;
        let stage = match e.stage {
            "inspect" => Inspect,
            "hash" => Hash,
            "diagnosed" => Ready,
            "validate" => Validate,
            "recheck" => Recheck,
            "sync" => Sync,
            "publish" => Publish,
            "done" => Done,
            _ if self.stage.get() >= Recheck => Write,
            _ => Analyze,
        };
        let unit = match stage {
            Inspect => Some("parts"),
            Hash | Recheck => Some("bytes"),
            Ready | Sync | Publish | Done => Some("files"),
            _ => None,
        };
        let now = Instant::now();
        let finish = unit.is_some() && e.completed == e.total && e.total != 0;
        if stage == self.stage.get()
            && !finish
            && self
                .last
                .get()
                .is_some_and(|last| now.duration_since(last) < Duration::from_millis(80))
        {
            return;
        }
        self.last.set(Some(now));
        self.stage.set(stage);
        (self.sink)(&Progress {
            protocol_version: PROTOCOL_VERSION,
            engine_version: ENGINE_VERSION,
            stage,
            completed: unit.map(|_| e.completed),
            total: unit.map(|_| e.total),
            unit,
            wait_ms: e.wait_ms,
        });
    }
}
