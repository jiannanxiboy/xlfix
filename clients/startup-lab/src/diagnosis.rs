//! Read-only experiment. Use the shipping desktop file adapter, including its
//! identity check, parallelism limits and cooperative cancellation.
use crate::{
    SIGNAL,
    storage::{Control, Source},
};
use serde_json::{Value, json};
use std::{
    ffi::OsString,
    os::windows::ffi::OsStringExt,
    path::PathBuf,
    sync::mpsc::{self, Receiver},
};
use windows_sys::{
    Win32::{
        Foundation::HWND,
        UI::{Controls::Dialogs::*, WindowsAndMessaging::PostMessageW},
    },
    core::w,
};
use xlfix_native::{
    DeadNames, Options, Scope,
    client::{self, PROTOCOL_VERSION, PreviewRequest},
};

pub fn pick(hwnd: HWND) -> Result<Option<PathBuf>, ()> {
    let mut file = vec![0u16; 32768];
    let mut info = OPENFILENAMEW {
        lStructSize: size_of::<OPENFILENAMEW>() as u32,
        hwndOwner: hwnd,
        lpstrFile: file.as_mut_ptr(),
        nMaxFile: file.len() as u32,
        nFilterIndex: 1,
        Flags: OFN_NOCHANGEDIR
            | OFN_PATHMUSTEXIST
            | OFN_EXPLORER
            | OFN_DONTADDTORECENT
            | OFN_FILEMUSTEXIST,
        lpstrTitle: w!("选择待诊断的工作簿"),
        lpstrFilter: w!("Excel 工作簿 (*.xlsx, *.xls)\0*.xlsx;*.xls\0"),
        ..Default::default()
    };
    if unsafe { GetOpenFileNameW(&mut info) } == 0 {
        return if unsafe { CommDlgExtendedError() } == 0 {
            Ok(None)
        } else {
            Err(())
        };
    }
    let n = file.iter().position(|&u| u == 0).ok_or(())?;
    Ok(Some(PathBuf::from(OsString::from_wide(&file[..n]))))
}

fn inspect(path: PathBuf, control: Control, sink: &client::Listener) -> client::Result<Value> {
    let (_source, session) = Source::open(path, control, |file, ext| {
        client::Session::<crate::storage::Desktop>::open(file, ext, sink)
    })?;
    let data = session.inspect()?;
    let catalog = client::capabilities();
    let include: Vec<_> = catalog
        .rules
        .iter()
        .filter(|r| r.format == data.report.format && r.rule.optional)
        .map(|r| r.rule.id.to_owned())
        .collect();
    let preview = |dead_names| {
        session.preview(PreviewRequest {
            protocol_version: PROTOCOL_VERSION.to_string(),
            options: Options {
                scope: Scope::Optimize,
                goals: None,
                include: include.clone(),
                dead_names,
            },
        })
    };
    let regular = preview(None)?;
    let has_names = data
        .report
        .metrics
        .get("single_char_names_candidates")
        .is_some_and(|&v| v > 0)
        || regular.actions.iter().any(|a| a.rule == "dead-names");
    let extended = has_names
        .then(|| preview(Some(DeadNames::Single)))
        .transpose()?;
    Ok(
        json!({"type":"report", "view":{"catalog":catalog,"data":data,"regular":regular,"extended":extended}}),
    )
}

pub struct Task {
    control: Control,
    pub messages: Receiver<String>,
}

impl Task {
    pub fn start(hwnd: HWND, path: PathBuf) -> std::io::Result<Self> {
        let handle = hwnd as usize;
        let (tx, messages) = mpsc::channel();
        let control = Control::default();
        let worker = control.clone();
        std::thread::Builder::new().name("xlfix-preview".into()).spawn(move || {
            let notify = |msg: Value| {
                if !worker.cancelled() && tx.send(msg.to_string()).is_ok() {
                    unsafe { PostMessageW(handle as HWND, SIGNAL, 0, 0); }
                }
            };
            notify(json!({"type":"begin", "name":path.file_name().unwrap_or_default().to_string_lossy(),
                          "bytes":path.metadata().map_or(0, |m|m.len())}));
            let result = inspect(path, worker.clone(), &|value| {
                notify(json!({"type":"progress", "value":value}));
            });
            notify(result.unwrap_or_else(|e| json!({"type":"error","code":e.code})));
        })?;
        Ok(Self { control, messages })
    }
}

impl Drop for Task {
    fn drop(&mut self) {
        self.control.cancel();
    }
}
