//! Per-window state. It is independent of Win32 and testable without Excel.
//! Callers drain effects after releasing the mutable borrow (COM can re-enter).
use crate::{
    engine::Book,
    job::{Completed, Job, Work},
    protocol::{Answer, Command, FileInfo, Origin, Reply},
    storage::{self, Control},
};
use serde::Serialize;
use serde_json::json;
use std::path::PathBuf;
use xlfix_bridge::Request;
use xlfix_native::client::{self, Code, Stage};

pub const HOME: &str = "xlfix · 外部文件";
pub enum Effect {
    Message(String),
    Title(String),
    Save,
    Fail,
}

#[derive(Default)]
pub struct Session {
    loaded: bool,
    ticket: u32,
    request: u32,
    file: Option<FileInfo>,
    book: Option<Box<Book>>,
    control: Control,
    job: Option<Job>,
    writing: bool,
    pending: Option<client::ExecuteRequest>,
    pub output: Option<PathBuf>,
    pub effects: Vec<Effect>,
    rejection: Option<&'static str>,
}

impl Session {
    pub fn running(&self) -> bool {
        self.job.is_some()
    }
    pub fn committing(&self) -> bool {
        self.control.committing()
    }
    pub fn saving(&self) -> Option<&FileInfo> {
        self.pending.as_ref().and(self.file.as_ref())
    }
    fn message(&mut self, message: impl Serialize) {
        self.effects.push(match serde_json::to_string(&message) {
            Ok(text) => Effect::Message(text),
            Err(_) => Effect::Fail,
        });
    }
    fn reply(&mut self, body: Answer<'_>) {
        self.message(Reply {
            ticket: self.ticket,
            request: self.request,
            body,
        });
    }
    fn title(&mut self, state: &str) {
        if let Some(file) = &self.file {
            self.effects.push(Effect::Title(file.title(state)));
        }
    }
    pub fn ready(&mut self) {
        self.loaded = true;
        self.notify();
    }
    fn notify(&mut self) {
        if !self.loaded {
            return;
        }
        if let Some(code) = self.rejection.take() {
            self.message(json!({ "kind": "rejected", "code": code }));
        } else if let Some(file) = &self.file {
            self.message(json!({ "kind": "selected", "file": file }));
        }
    }
    pub fn reject(&mut self, code: &'static str) {
        self.rejection = Some(code);
        self.notify();
    }

    pub fn load(&mut self, request: Request) {
        self.select(FileInfo::from_request(self.ticket + 1, request));
    }
    pub fn external(&mut self, path: PathBuf) {
        self.select(FileInfo::open(
            self.ticket + 1,
            path,
            Origin::External,
            None,
        ));
    }
    fn select(&mut self, result: Result<FileInfo, &'static str>) {
        if self.running() || self.pending.is_some() {
            return;
        }
        let file = match result {
            Ok(file) => file,
            Err(code) => return self.reject(code),
        };
        let control = Control::default();
        // Overlap native file work with cold WebView startup. Do not send data
        // before a matching analyze request arrives from the mounted page.
        let work = Work::Analyze(file.path.clone(), file.size);
        let Ok(job) = Job::start(None, work, control.clone()) else {
            return self.reject("RUNTIME");
        };
        self.output = None;
        self.book = None;
        self.rejection = None;
        self.control = control;
        self.job = Some(job);
        self.ticket = file.ticket;
        self.request = 1;
        self.writing = false;
        self.file = Some(file);
        self.title("正在诊断");
        self.notify();
    }

    fn next(&mut self, ticket: u32, request: u32) -> bool {
        if self.ticket != ticket
            || self.file.is_none()
            || self.request.checked_add(1) != Some(request)
            || self.pending.is_some()
        {
            return false;
        }
        self.request = request;
        true
    }

    pub fn handle(&mut self, command: Command) {
        use Command::*;
        match command {
            Analyze { ticket, request } if self.request == 1 && self.next(ticket, request) => {
                if let Some(job) = &mut self.job {
                    job.request = Some(request);
                }
            }
            Preview {
                ticket,
                request,
                options,
            } if self.book.is_some() && self.next(ticket, request) => {
                let book = self.book.take().unwrap();
                self.start(Work::Preview(book, options));
            }
            Execute {
                ticket,
                request,
                singles,
                selected,
                confirmed,
            } if self.book.is_some() && self.next(ticket, request) => {
                match self
                    .book
                    .as_ref()
                    .unwrap()
                    .selection(singles, &selected, confirmed)
                {
                    Ok(plan) => {
                        self.pending = Some(plan);
                        self.effects.push(Effect::Save);
                    }
                    Err(e) => self.reply(Answer::failure(e, false)),
                }
            }
            Cancel { ticket } if ticket == self.ticket && self.running() => {
                self.cancel();
            }
            Review { ticket } if ticket == self.ticket && self.book.is_some() => {
                self.title("诊断完成")
            }
            // A client can reject the catalog before requesting analysis.
            // Drain that speculative worker even though there is no request
            // to deliver the result to. Never interrupt a write via Release.
            Release { ticket }
                if ticket == self.ticket
                    && self.job.as_ref().is_some_and(|j| j.request.is_none()) =>
            {
                self.cancel();
                self.file = None;
                self.title_home();
            }
            Release { ticket } if ticket == self.ticket && !self.running() => {
                self.pending = None;
                self.file = None;
                self.book = None;
                // Keep only the published output for the native "reveal" action.
            }
            Home {} if !self.running() => {
                self.pending = None;
                self.file = None;
                self.book = None;
                self.output = None;
                self.title_home();
            }
            _ => {} // Stale tickets and replayed requests have no effect.
        }
    }

    pub fn save(&mut self, picked: Result<Option<PathBuf>, &'static str>) {
        let Some(plan) = self.pending.take() else {
            return;
        };
        let path = match picked {
            Ok(Some(path)) => path,
            Ok(None) => return self.reply(Answer::Ok { data: None }),
            Err(_) => return self.reply(Answer::failure(Code::Write.at(Stage::Validate), true)),
        };
        if let Err(error) = storage::check_name(&path, self.file.as_ref().unwrap().format) {
            return self.reply(Answer::failure(error, true));
        }
        self.writing = true;
        self.title("正在生成副本");
        let book = self.book.take().unwrap();
        self.start(Work::Execute(book, plan, path));
    }

    fn start(&mut self, work: Work) {
        match Job::start(Some(self.request), work, self.control.clone()) {
            Ok(job) => self.job = Some(job),
            Err(error) => {
                self.title("未完成");
                self.reply(Answer::failure(error, false));
            }
        }
    }
    pub fn cancel(&self) {
        self.control.cancel();
    }

    fn title_home(&mut self) {
        self.effects.push(Effect::Title(HOME.into()));
    }

    pub fn poll(&mut self, closing: bool) {
        let Some(job) = self.job.as_ref() else { return };
        let finished = job.finished();
        if closing || self.file.is_none() {
            if finished {
                let _ = self.job.take().unwrap().join();
            }
            return;
        }
        let Some(request) = job.request else { return };
        let events: Vec<_> = job.events.try_iter().take(256).collect();
        for body in events {
            self.message(Reply {
                ticket: self.ticket,
                request,
                body,
            });
        }
        if !finished {
            return;
        }
        let result = self.job.take().unwrap().join();
        let stage = if self.writing {
            Stage::Write
        } else {
            Stage::Analyze
        };
        if self.control.cancelled() {
            self.title_home();
            self.reply(Answer::interrupted(true, stage));
            return;
        }
        match result {
            Ok(Ok(Completed::Review(book, data))) => {
                self.book = Some(book);
                self.reply(Answer::Ok { data: Some(&data) });
            }
            Ok(Ok(Completed::Published(path, data))) => {
                self.output = Some(path);
                self.title("已另存");
                self.reply(Answer::Ok { data: Some(&data) });
            }
            Ok(Err(error)) => {
                self.title("未完成");
                self.reply(Answer::failure(error, false));
            }
            Err(_) => {
                self.title("未完成");
                self.reply(Answer::interrupted(false, stage));
            }
        }
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        // Even an unexpected exit must not strand the staging file.
        if let Some(job) = self.job.take() {
            self.control.cancel();
            let _ = job.join();
        }
    }
}
