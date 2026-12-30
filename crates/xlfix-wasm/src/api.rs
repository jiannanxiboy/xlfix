//! One analysis per worker. All public messages are copies, never WASM pointers.
use crate::host::{Browser, Source};
use serde::Serialize;
use std::cell::RefCell;
use xlfix_core::{
    client::{self, Code, Result, Session, Stage},
    platform::Compression,
};

thread_local! {
    static SESSION: RefCell<Option<Session<Browser>>> = const { RefCell::new(None) };
    static REQUEST: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
}

#[link(wasm_import_module = "lab")]
unsafe extern "C" {
    fn message(kind: u32, data: *const u8, len: usize);
}

// Worker writes JSON into this owned buffer synchronously before plan/execute.
#[unsafe(no_mangle)]
pub extern "C" fn reserve(len: usize) -> *mut u8 {
    if len > client::REQUEST_BYTES {
        return std::ptr::null_mut();
    }
    REQUEST.with_borrow_mut(|buf| {
        buf.resize(len, 0);
        buf.as_mut_ptr()
    })
}

fn request<T: serde::de::DeserializeOwned>(stage: Stage) -> Result<T> {
    let bytes = REQUEST.take();
    serde_json::from_slice(&bytes).map_err(|_| Code::InvalidRequest.at(stage))
}

#[unsafe(no_mangle)]
pub extern "C" fn catalog() {
    send(5, &client::capabilities());
}

// Older hosts never opt in and receive exactly the v0.2 message kinds.
#[unsafe(no_mangle)]
pub extern "C" fn enable_trace() {
    client::trace::enable(|event| send(6, event));
}

fn send(kind: u32, value: &impl Serialize) {
    let data = serde_json::to_vec(value).expect("serializable engine response");
    // Copied by the worker before returning.
    unsafe { message(kind, data.as_ptr(), data.len()) };
}

fn progress(event: &client::Progress) {
    send(0, event);
}
fn report(result: Result<()>) {
    if let Err(e) = result {
        send(3, &e);
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn inspect(fast: bool, extension: u32) {
    inspect_inner(fast, extension, false);
}

#[unsafe(no_mangle)]
pub extern "C" fn inspect_with_performance(fast: bool, extension: u32) {
    inspect_inner(fast, extension, true);
}

#[derive(Serialize)]
struct Profiled<'a> {
    #[serde(flatten)]
    analysis: client::Inspection<'a>,
    performance: client::performance::Profile,
}

fn inspect_inner(fast: bool, extension: u32, collect: bool) {
    report((|| {
        if SESSION.with_borrow(Option::is_some) {
            return Err(Code::InvalidState.at(Stage::Inspect));
        }
        let compression = if fast {
            Compression::ExperimentalFast
        } else {
            Compression::Excel
        };
        let ext = match extension {
            0 => "xlsx",
            1 => "xls",
            _ => "",
        };
        let source = Box::new(Source::new(compression));
        let session = if collect {
            let (session, performance) =
                Session::<Browser>::open_with_performance(source, ext, &progress)?;
            send(
                1,
                &Profiled {
                    analysis: session.inspect()?,
                    performance,
                },
            );
            session
        } else {
            let session = Session::open(source, ext, &progress)?;
            send(1, &session.inspect()?);
            session
        };
        SESSION.set(Some(session));
        Ok(())
    })());
}

#[unsafe(no_mangle)]
pub extern "C" fn plan() {
    report(SESSION.with_borrow(|slot| {
        let session = slot.as_ref().ok_or(Code::InvalidState.at(Stage::Preview))?;
        send(4, &session.preview(request(Stage::Preview)?)?);
        Ok(())
    }));
}

#[unsafe(no_mangle)]
pub extern "C" fn execute() {
    report(SESSION.with_borrow_mut(|slot| {
        let session = slot
            .as_mut()
            .ok_or(Code::InvalidState.at(Stage::Validate))?;
        let result = session.execute(request(Stage::Validate)?, &(), &progress)?;
        send(2, &result);
        *slot = None;
        Ok(())
    }));
}
