//! Shared presentation model, background work and native Windows file picker.
use super::{Event, Request, start};
use std::{
    ffi::OsString,
    os::windows::ffi::OsStringExt,
    path::PathBuf,
    ptr::null_mut,
    sync::mpsc::{self, Receiver, TryRecvError},
    time::Duration,
};
use windows_sys::{
    Win32::{
        System::Com::*,
        UI::{
            Controls::Dialogs::*, Input::KeyboardAndMouse::GetActiveWindow, WindowsAndMessaging::*,
        },
    },
    core::w,
};

pub const TICK: Duration = Duration::from_millis(40);

pub fn error() {
    unsafe {
        MessageBoxW(
            null_mut(),
            w!("无法启动诊断，请检查本地安装和启动参数。"),
            w!("xlfix  ·  工作簿诊断"),
            MB_ICONERROR,
        );
    }
}

// Run the modal Win32 loop outside the framework's render callback. GetActiveWindow
// returns a window on the calling thread, unlike the global GetForegroundWindow.
fn pick(owner: isize) -> Result<Option<PathBuf>, ()> {
    let mut buf = vec![0u16; 32768];
    let mut dialog = OPENFILENAMEW {
        lStructSize: size_of::<OPENFILENAMEW>() as u32,
        hwndOwner: owner as _,
        lpstrFilter: w!("Excel 工作簿 (*.xlsx, *.xls)\0*.xlsx;*.xls\0"),
        lpstrFile: buf.as_mut_ptr(),
        nMaxFile: buf.len() as u32,
        Flags: OFN_EXPLORER
            | OFN_FILEMUSTEXIST
            | OFN_NOCHANGEDIR
            | OFN_DONTADDTORECENT
            | OFN_PATHMUSTEXIST,
        ..Default::default()
    };
    unsafe {
        if CoInitializeEx(std::ptr::null(), COINIT_APARTMENTTHREADED as u32) < 0 {
            return Err(());
        }
        let res = if GetOpenFileNameW(&mut dialog) != 0 {
            let n = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
            Ok(Some(OsString::from_wide(&buf[..n]).into()))
        } else if CommDlgExtendedError() != 0 {
            Err(())
        } else {
            Ok(None)
        };
        CoUninitialize();
        res
    }
}

pub struct Model {
    pub source: String,
    pub file: String,
    pub status: String,
    pub details: String,
    picker: Option<Receiver<Result<Option<PathBuf>, ()>>>,
    task: Option<Receiver<Event>>,
}

impl Model {
    pub fn new(job: Request) -> Self {
        let mut m = Self {
            source: "xlfix    /    外部文件".into(),
            file: "选择要诊断的工作簿".into(),
            status: "支持 XLSX 和 Excel 97–2003 XLS".into(),
            details: "请选择可信的本地文件。无需在 Excel 中打开原件。".into(),
            picker: None,
            task: None,
        };
        match job {
            Request::External => (),
            Request::Saved { path, dirty } => m.analyze(
                path,
                None,
                if dirty {
                    "已保存版本   ·   未包含当前未保存的更改"
                } else {
                    "已保存版本"
                },
            ),
            Request::Snapshot { path, name } => {
                m.analyze(path, Some(name), "当前编辑快照   ·   不包含快照之后的更改")
            }
        }
        m
    }
    pub fn busy(&self) -> bool {
        self.task.is_some() || self.picker.is_some()
    }
    pub fn choose(&mut self) {
        if self.busy() {
            return;
        }
        let (tx, rx) = mpsc::channel();
        let owner = unsafe { GetActiveWindow() } as isize;
        if std::thread::Builder::new()
            .name("picker".into())
            .spawn(move || {
                let _ = tx.send(pick(owner));
            })
            .is_ok()
        {
            self.picker = Some(rx)
        } else {
            self.status = "无法打开文件选择窗口，请重试。".into()
        }
    }
    fn analyze(&mut self, path: PathBuf, name: Option<String>, source: &str) {
        self.source = format!("xlfix    /    {source}");
        self.file = name.unwrap_or_else(|| {
            path.file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned()
        });
        self.status = "正在读取工作簿…".into();
        self.details.clear();
        match start(path) {
            Ok(rx) => self.task = Some(rx),
            Err(_) => self.status = "无法启动诊断线程。".into(),
        }
    }
    pub fn poll(&mut self) -> bool {
        if let Some(rx) = &self.picker {
            match rx.try_recv() {
                Err(TryRecvError::Empty) => return false,
                Ok(Ok(Some(path))) => self.analyze(path, None, "外部文件"),
                Ok(Ok(None)) => (),
                _ => self.status = "无法打开文件选择窗口，请重试。".into(),
            }
            self.picker = None;
            return true;
        }
        let mut changed = false;
        while let Some(rx) = &self.task {
            match rx.try_recv() {
                Ok(Event::Progress(text)) => {
                    self.status = text.into();
                    changed = true;
                    continue;
                }
                Ok(Event::Done(title, details)) => {
                    self.status = title;
                    self.details = details.replace("\r\n", "\n");
                }
                Err(TryRecvError::Disconnected) => self.status = "诊断意外结束。".into(),
                Err(TryRecvError::Empty) => break,
            }
            self.task = None;
            changed = true
        }
        changed
    }
}
