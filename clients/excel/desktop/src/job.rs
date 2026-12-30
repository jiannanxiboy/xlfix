//! One worker owns the entire book during each operation. No WebView2/Excel
//! object or window handle crosses a thread boundary. Progress is bounded and
//! best effort. The terminal result is delivered by the JoinHandle, never lost.
use crate::{
    engine::{Book, Payload},
    storage::Control,
};
use serde::Serialize;
use serde_json::value::to_raw_value;
use std::{
    cell::OnceCell,
    path::PathBuf,
    sync::mpsc::{self, Receiver, SyncSender},
    thread::{self, JoinHandle},
};
use xlfix_native::{
    Options,
    client::{self, Code, ExecuteRequest, Stage, trace},
};

pub enum Work {
    Analyze(PathBuf, u64),
    Preview(Box<Book>, Options),
    Execute(Box<Book>, ExecuteRequest, PathBuf),
}
pub enum Completed {
    Review(Box<Book>, Payload),
    Published(PathBuf, Payload),
}

#[derive(Serialize)]
#[serde(tag = "kind", content = "data", rename_all = "snake_case")]
pub enum Event {
    Progress(client::Progress),
    Trace(trace::Detail),
}

thread_local! {
    static EVENTS: OnceCell<SyncSender<Event>> = const { OnceCell::new() };
}
fn emit(event: Event) {
    EVENTS.with(|cell| {
        if let Some(tx) = cell.get() {
            let _ = tx.try_send(event);
        }
    });
}

impl Work {
    fn run(self, control: Control, tx: SyncSender<Event>) -> client::Result<Completed> {
        EVENTS.with(|events| {
            let _ = events.set(tx);
        });
        trace::enable(|detail| emit(Event::Trace(*detail)));
        let sink =
            |progress: &client::Progress| emit(Event::Progress(client::Progress { ..*progress }));
        match self {
            Self::Analyze(path, size) => {
                let (book, data) = Book::inspect(path, size, control, &sink)?;
                Ok(Completed::Review(Box::new(book), data))
            }
            Self::Preview(mut book, options) => {
                let data = book.preview(options)?;
                Ok(Completed::Review(book, data))
            }
            Self::Execute(book, request, path) => {
                #[derive(Serialize)]
                struct Publication {
                    data: client::Outcome,
                    saved: String,
                }
                let saved = path
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned();
                let data = book.execute(request, path.clone(), &sink)?;
                let response = to_raw_value(&Publication { data, saved })
                    .map_err(|_| Code::Capacity.at(Stage::Done))?;
                Ok(Completed::Published(path, response))
            }
        }
    }
}

pub struct Job {
    pub request: Option<u32>,
    pub events: Receiver<Event>,
    handle: JoinHandle<client::Result<Completed>>,
}
impl Job {
    pub fn start(request: Option<u32>, work: Work, control: Control) -> client::Result<Self> {
        let (tx, events) = mpsc::sync_channel(256);
        let handle = thread::Builder::new()
            .name("xlfix-worker".into())
            .spawn(move || work.run(control, tx))
            .map_err(|_| Code::Capacity.at(Stage::Inspect))?;
        Ok(Self {
            request,
            events,
            handle,
        })
    }
    pub fn finished(&self) -> bool {
        self.handle.is_finished()
    }
    pub fn join(self) -> thread::Result<client::Result<Completed>> {
        self.handle.join()
    }
}
