//! Optional diagnostics on the calling thread (WASM Worker or native job).
//! Neither the callback nor its state has access to names.
use serde::Serialize;
use std::{
    cell::RefCell,
    time::{Duration, Instant},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Step {
    Format,
    ZipDirectory,
    ZipCrc,
    ZipMetadata,
    BiffContainer,
    Hash,
    Workbook,
    Styles,
    BlankScan,
    BlankRefs,
    BlankPlan,
    LinkTitles,
    References,
    OpenScan,
    OpenXml,
    Names,
    LinkCache,
    Biff,
    Strings,
    Display,
    Plans,
    Validate,
    Recheck,
    Write,
    Copy,
    Rewrite,
    BlankWrite,
    LinkWrite,
    StylesWrite,
    WorkbookWrite,
    Compress,
    Append,
    Seal,
    BiffRebuild,
    Sort,
    SheetWrite,
    Patch,
    Views,
    SizeFallback,
    Publish,
}

#[derive(Debug, Clone, Copy, Serialize)]
pub struct Detail {
    pub step: Step,
    // Sequence of work units, not a workbook or ZIP identifier.
    pub ordinal: u32,
    pub completed: u64,
    pub total: u64,
}

struct Trace {
    send: fn(&Detail),
    current: Option<Step>,
    ordinal: u32,
    last: Option<Instant>,
}

thread_local! {
    static TRACE: RefCell<Option<Trace>> = const { RefCell::new(None) };
}

pub fn enable(send: fn(&Detail)) {
    TRACE.set(Some(Trace {
        send,
        current: None,
        ordinal: 0,
        last: None,
    }));
}

pub(crate) fn begin(step: Step) {
    update(Some(step), true, 0, 0);
}

fn update(step: Option<Step>, start: bool, completed: u64, total: u64) {
    TRACE.with_borrow_mut(|slot| {
        let Some(trace) = slot else { return };
        // Reading SST continuation records also advances the BIFF cursor.
        // Keep the string counter until the explicit return to the outer walk.
        if !start && step == Some(Step::Biff) && trace.current == Some(Step::Strings) {
            return;
        }
        let Some(step) = step.or(trace.current) else {
            return;
        };
        let changed = trace.current != Some(step);
        if start || changed {
            trace.current = Some(step);
            trace.ordinal = trace.ordinal.saturating_add(1);
        }
        // Report a change of work immediately. Coalesce adjacent tiny parts,
        // retaining their actual sequence number for the next sample.
        let now = Instant::now();
        if !changed
            && trace
                .last
                .is_some_and(|last| now.duration_since(last) < Duration::from_millis(120))
        {
            return;
        }
        trace.last = Some(now);
        (trace.send)(&Detail {
            step,
            ordinal: trace.ordinal,
            completed,
            total,
        });
    });
}

pub(crate) fn observe(stage: &str, completed: u64, total: u64) {
    use Step::*;
    // Explicit work boundaries select the unit for byte counters. In
    // particular, "copy" also feeds the streaming compressor and BIFF writer.
    let step = match stage {
        "hash" => Hash,
        "validate" => Validate,
        "recheck" => Recheck,
        "biff" => Biff,
        "biff-rebuild" => BiffRebuild,
        "sort" => Sort,
        "sheet-write" => SheetWrite,
        "patch" => Patch,
        "normal-view" => Views,
        "seal" => Seal,
        "publish" => Publish,
        "workbook-read" | "workbook-refs" | "styles" | "blank-scan" | "blank-plan"
        | "blank-refs" | "open-scan" | "open-xml" | "scan" | "references" | "link-read"
        | "copy" | "raw-copy" | "rewrite" | "blank-write" | "zip-crc" => {
            return update(None, false, completed, total);
        }
        _ => return,
    };
    update(Some(step), false, completed, total);
}

#[cfg(test)]
mod tests {
    use super::*;
    thread_local! {
        static EVENTS: RefCell<Vec<Detail>> = const { RefCell::new(Vec::new()) };
    }
    #[test]
    fn boundaries_survive_throttling_and_never_forward_unknown_strings() {
        enable(|p| EVENTS.with_borrow_mut(|events| events.push(*p)));
        begin(Step::ZipCrc);
        observe("zip-crc", 3, 4);
        begin(Step::ZipCrc);
        observe("private.xlsx", 1, 1);
        observe("hash", 0, 16);
        begin(Step::References);
        observe("scan", 1, 2);
        begin(Step::Compress);
        observe("copy", 1, 2);
        observe("seal", 0, 1);
        let events = EVENTS.take();
        let mut steps: Vec<_> = events.iter().map(|e| e.step).collect();
        steps.dedup();
        assert_eq!(
            steps,
            [
                Step::ZipCrc,
                Step::Hash,
                Step::References,
                Step::Compress,
                Step::Seal
            ]
        );
        assert_eq!(events.last().unwrap().ordinal, 6);
    }

    #[test]
    fn continuing_a_shared_string_does_not_mix_string_and_byte_counters() {
        enable(|p| EVENTS.with_borrow_mut(|events| events.push(*p)));
        begin(Step::Strings);
        observe("biff", 1024, 2048);
        begin(Step::Biff);
        let events = EVENTS.take();
        assert_eq!(events.len(), 2);
        assert_eq!(events[0].step, Step::Strings);
        assert_eq!(events[1].step, Step::Biff);
        assert_eq!(events[1].total, 0);
    }
}
