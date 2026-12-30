//! Win32 shell. UI state, dialogs and WebView2 stay on the STA. The Excel
//! process only hands off a request and never waits for this message loop.
use crate::{
    dialogs, entry,
    protocol::{BRIDGE, Command},
    session::{Effect, HOME, Session},
    web,
};
use serde_json::json;
use std::{
    cell::{Cell, OnceCell, RefCell},
    collections::VecDeque,
    env,
    ffi::OsString,
    os::windows::ffi::OsStringExt,
    path::PathBuf,
    ptr::{null, null_mut},
};
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize};
use windows_sys::{
    Win32::{
        Foundation::*,
        Graphics::Gdi::*,
        System::LibraryLoader::GetModuleHandleW,
        UI::{HiDpi::*, Input::KeyboardAndMouse::*, Shell::*, WindowsAndMessaging::*},
    },
    core::w,
};
use xlfix_bridge::Request;
use xlfix_native::client::PROTOCOL_VERSION;

const CLASS: *const u16 = w!("XlfixDesktop");
const START: u32 = WM_APP + 1;
const COMMAND: u32 = WM_APP + 2;
pub const FAILED: u32 = WM_APP + 3;
pub const PICK: u32 = WM_APP + 4;
pub const HELP: u32 = WM_APP + 5;
pub const THEME: u32 = WM_APP + 6;
const LOAD_TIMEOUT: usize = 1;
const DIALOG_VISIBLE: usize = 2;
const POLL: usize = 3;
const HANDOFF: usize = 4;

pub struct Ui {
    root: HWND,
    frame: HWND,
    first: Cell<HWND>,
    pub ctrl: RefCell<Option<web::Controller>>,
    profile: PathBuf,
    queue: RefCell<VecDeque<(Command, Option<PathBuf>)>>,
    session: RefCell<Session>,
    started: Cell<bool>,
    loaded: Cell<bool>,
    wants_help: Cell<bool>,
    dialog: Cell<bool>,
    closing: Cell<bool>,
    failed: Cell<bool>,
}

thread_local! { static UI: OnceCell<Ui> = const { OnceCell::new() }; }
pub fn with_ui(f: impl FnOnce(&Ui)) {
    UI.with(|cell| {
        if let Some(ui) = cell.get() {
            f(ui);
        }
    })
}
pub fn client_rect(hwnd: HWND) -> RECT {
    let mut r = RECT::default();
    unsafe {
        GetClientRect(hwnd, &mut r);
    }
    r
}
pub fn post(hwnd: HWND, msg: u32) {
    unsafe {
        PostMessageW(hwnd, msg, 0, 0);
    }
}

impl Ui {
    pub fn enqueue(&self, cmd: Command, path: Option<PathBuf>) {
        let mut queue = self.queue.borrow_mut();
        if queue.len() >= 32 {
            return post(self.root, FAILED);
        }
        queue.push_back((cmd, path));
        post(self.root, COMMAND);
    }

    fn title(&self, title: &str) {
        let text: Vec<_> = title.encode_utf16().chain([0]).collect();
        unsafe {
            SetWindowTextW(self.root, text.as_ptr());
        }
    }
    fn start(&self) {
        if self.closing.get() || self.started.replace(true) {
            return;
        }
        unsafe {
            SetTimer(self.root, LOAD_TIMEOUT, 30000, None);
        }
        if web::start(self.root, self.frame, &self.profile).is_err() {
            post(self.root, FAILED);
        }
    }
    fn send(&self, msg: &str) {
        let ctrl = self.ctrl.borrow().clone();
        if let Some(ctrl) = ctrl
            && web::send(&ctrl, msg).is_err()
        {
            post(self.root, FAILED);
        }
    }

    fn effects(&self) {
        let effects = std::mem::take(&mut self.session.borrow_mut().effects);
        for effect in effects {
            match effect {
                Effect::Message(msg) => self.send(&msg),
                Effect::Title(text) => self.title(&text),
                Effect::Save => self.save(),
                Effect::Fail => post(self.root, FAILED),
            }
        }
        unsafe {
            if self.session.borrow().running() {
                SetTimer(self.root, POLL, 16, None);
            } else {
                KillTimer(self.root, POLL);
            }
        }
    }

    fn selected(&self, path: Result<PathBuf, &'static str>) {
        if self.session.borrow().running() || self.closing.get() {
            return;
        }
        match path {
            Ok(path) => self.session.borrow_mut().external(path),
            Err(code) => self.session.borrow_mut().reject(code),
        }
        if self.session.borrow().running() {
            entry::busy(self.first.get());
        }
        self.start();
        self.effects();
        self.present();
    }

    fn open(&self) {
        if self.closing.get() || self.session.borrow().running() || self.dialog.replace(true) {
            return;
        }
        // Give the common dialog priority on cold machines. Only start the
        // browser once the picker is visible or a file has been accepted.
        if !self.started.get() {
            unsafe {
                SetTimer(self.root, DIALOG_VISIBLE, 16, None);
            }
        }
        let picked = dialogs::choose(self.root, None);
        unsafe {
            KillTimer(self.root, DIALOG_VISIBLE);
        }
        self.dialog.set(false);
        if self.failed.get() {
            return self.close();
        }
        match picked {
            Ok(Some(path)) => self.selected(Ok(path)),
            Err(_) => self.selected(Err("READ")),
            Ok(None) => {
                self.present();
                self.focus();
            }
        }
    }

    fn save(&self) {
        let Some((name, format, folder)) = self
            .session
            .borrow()
            .saving()
            .map(|f| (f.name.clone(), f.format, f.folder().map(PathBuf::from)))
        else {
            return;
        };
        self.dialog.set(true);
        let picked = dialogs::choose(self.root, Some((&name, format, folder.as_deref())));
        self.dialog.set(false);
        if self.failed.get() {
            return self.close();
        }
        self.session.borrow_mut().save(picked);
        self.focus();
        self.effects();
    }

    fn receive(&self) {
        let command = self.queue.borrow_mut().pop_front();
        let Some((cmd, path)) = command else { return };
        if self.closing.get() {
            return;
        }
        match cmd {
            Command::Ready { bridge, protocol } => {
                if bridge != BRIDGE || protocol != PROTOCOL_VERSION || self.loaded.replace(true) {
                    return post(self.root, FAILED);
                }
                unsafe {
                    KillTimer(self.root, LOAD_TIMEOUT);
                }
                self.send_theme();
                self.session.borrow_mut().ready();
                self.effects();
                self.present();
                if self.wants_help.replace(false) {
                    self.help();
                }
            }
            _ if !self.loaded.get() => return post(self.root, FAILED),
            Command::Painted {} => self.handoff(),
            _ if self.dialog.get() => return,
            Command::Pick {} => self.open(),
            Command::Drop {} => self.selected(path.ok_or("READ")),
            Command::Reveal {} => {
                let output = self.session.borrow().output.clone();
                if let Some(path) = output
                    && !dialogs::reveal(self.root, &path)
                {
                    self.send(r#"{"kind":"reveal_failed"}"#);
                }
            }
            other => {
                let mut session = self.session.borrow_mut();
                session.handle(other);
                // A small file often finishes before Vue attaches. Deliver the
                // result in this turn instead of waiting for the progress timer.
                session.poll(false);
            }
        }
        self.effects();
    }

    fn present(&self) {
        if self.loaded.get() && !self.dialog.get() && !self.first.get().is_null() {
            unsafe {
                SetTimer(self.root, LOAD_TIMEOUT, 30000, None);
            }
            self.send(r#"{"kind":"present"}"#);
        }
    }
    fn send_theme(&self) {
        if !self.first.get().is_null() && self.loaded.get() {
            self.send(&json!({"kind":"theme", "dark":entry::dark(self.first.get())}).to_string());
        }
    }
    fn help(&self) {
        if self.loaded.get() {
            self.send(r#"{"kind":"help"}"#);
        } else {
            self.wants_help.set(true);
            self.start();
        }
    }
    fn handoff(&self) {
        let first = self.first.get();
        if first.is_null() {
            return;
        }
        unsafe {
            let capture = GetCapture();
            if capture == first || IsChild(first, capture) != 0 {
                SetTimer(self.root, HANDOFF, 32, None);
                return;
            }
            KillTimer(self.root, HANDOFF);
            KillTimer(self.root, LOAD_TIMEOUT);
            self.first.set(null_mut());
            DragAcceptFiles(self.root, 0);
            DestroyWindow(first);
        }
        self.focus();
    }
    fn focus(&self) {
        if self.dialog.get() || !self.first.get().is_null() {
            return;
        }
        let ctrl = self.ctrl.borrow().clone();
        if let Some(ctrl) = ctrl {
            web::focus(&ctrl);
        }
    }
    fn resize(&self) {
        let r = client_rect(self.root);
        unsafe {
            MoveWindow(self.frame, 0, 0, r.right, r.bottom, 1);
            if !self.first.get().is_null() {
                MoveWindow(self.first.get(), 0, 0, r.right, r.bottom, 1);
            }
        }
        let ctrl = self.ctrl.borrow().clone();
        if let Some(ctrl) = ctrl {
            let _ = web::resize(&ctrl, self.frame);
        }
    }

    fn poll(&self) {
        self.session.borrow_mut().poll(self.closing.get());
        if self.closing.get() && !self.session.borrow().running() {
            self.finish();
        } else {
            self.effects();
        }
    }
    fn close(&self) {
        if self.dialog.get() || self.closing.replace(true) {
            return;
        }
        self.session.borrow().cancel();
        if self.session.borrow().running() {
            self.title(if self.session.borrow().committing() {
                "xlfix · 正在完成保存"
            } else {
                "xlfix · 正在取消"
            });
            unsafe {
                SetTimer(self.root, POLL, 20, None);
            }
        } else {
            self.finish();
        }
    }
    fn finish(&self) {
        unsafe {
            KillTimer(self.root, POLL);
            KillTimer(self.root, LOAD_TIMEOUT);
            KillTimer(self.root, HANDOFF);
        }
        let ctrl = self.ctrl.borrow_mut().take();
        if let Some(ctrl) = ctrl {
            unsafe {
                let _ = ctrl.Close();
            }
        }
        if self.failed.get() {
            dialogs::error(
                self.root,
                "无法运行本地界面。请检查 Microsoft Edge WebView2 运行时和本地安装，再重新打开窗口。",
            );
        }
        unsafe {
            DestroyWindow(self.root);
        }
    }
}

fn dropped(drop: HDROP) -> Result<PathBuf, &'static str> {
    unsafe {
        let count = DragQueryFileW(drop, u32::MAX, null_mut(), 0);
        let mut buf = vec![0; 32768];
        let n = DragQueryFileW(drop, 0, buf.as_mut_ptr(), buf.len() as u32);
        DragFinish(drop);
        if count != 1 {
            return Err("MULTIPLE");
        }
        if n == 0 || n as usize >= buf.len() - 1 {
            return Err("READ");
        }
        Ok(OsString::from_wide(&buf[..n as usize]).into())
    }
}

unsafe extern "system" fn proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        match msg {
            WM_SIZE if w != SIZE_MINIMIZED as usize => with_ui(|ui| {
                ui.resize();
                if w == SIZE_MAXIMIZED as usize {
                    post(hwnd, START);
                }
            }),
            WM_SIZING => post(hwnd, START),
            WM_DPICHANGED => {
                let r = &*(l as *const RECT);
                SetWindowPos(
                    hwnd,
                    null_mut(),
                    r.left,
                    r.top,
                    r.right - r.left,
                    r.bottom - r.top,
                    SWP_NOACTIVATE | SWP_NOZORDER,
                );
            }
            WM_GETMINMAXINFO => {
                let sizes = &mut *(l as *mut MINMAXINFO);
                let dpi = GetDpiForWindow(hwnd).max(96) as i32;
                sizes.ptMinTrackSize = POINT {
                    x: 460 * dpi / 96,
                    y: 440 * dpi / 96,
                };
            }
            WM_MOVE => with_ui(|ui| {
                let ctrl = ui.ctrl.borrow().clone();
                if let Some(ctrl) = ctrl {
                    let _ = ctrl.NotifyParentWindowPositionChanged();
                }
            }),
            WM_SETFOCUS => with_ui(Ui::focus),
            WM_CLOSE => with_ui(Ui::close),
            WM_DESTROY => PostQuitMessage(0),
            WM_DROPFILES => {
                let file = dropped(w as HDROP);
                with_ui(|ui| {
                    if !ui.first.get().is_null() && !ui.dialog.get() {
                        ui.selected(file);
                    }
                });
            }
            WM_TIMER => match w {
                // An iconified WebView may suspend animation frames until restored.
                LOAD_TIMEOUT if IsIconic(hwnd) == 0 => {
                    KillTimer(hwnd, LOAD_TIMEOUT);
                    post(hwnd, FAILED);
                }
                DIALOG_VISIBLE => {
                    let popup = GetLastActivePopup(hwnd);
                    if popup != hwnd && IsWindowVisible(popup) != 0 {
                        KillTimer(hwnd, DIALOG_VISIBLE);
                        post(hwnd, START);
                    }
                }
                POLL => with_ui(Ui::poll),
                HANDOFF => with_ui(Ui::handoff),
                _ => (),
            },
            START => with_ui(Ui::start),
            FAILED => with_ui(|ui| {
                ui.failed.set(true);
                ui.close();
            }),
            COMMAND => with_ui(Ui::receive),
            PICK => with_ui(Ui::open),
            HELP => with_ui(Ui::help),
            THEME => with_ui(|ui| {
                if !ui.first.get().is_null() {
                    entry::toggle(ui.first.get());
                    ui.send_theme();
                }
            }),
            _ => return DefWindowProcW(hwnd, msg, w, l),
        }
    }
    0
}

fn window(profile: PathBuf) -> anyhow::Result<Ui> {
    unsafe {
        let instance = GetModuleHandleW(null());
        let class = WNDCLASSW {
            hInstance: instance,
            lpfnWndProc: Some(proc),
            hCursor: LoadCursorW(null_mut(), IDC_ARROW),
            lpszClassName: CLASS,
            hbrBackground: (COLOR_WINDOW + 1) as _,
            ..Default::default()
        };
        let cover = WNDCLASSW {
            lpfnWndProc: Some(entry::proc),
            lpszClassName: entry::CLASS,
            style: CS_HREDRAW | CS_VREDRAW,
            ..class
        };
        anyhow::ensure!(RegisterClassW(&class) != 0 && RegisterClassW(&cover) != 0);
        let dpi = GetDpiForSystem();
        let style = WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN;
        let mut size = RECT {
            right: entry::WIDTH * dpi as i32 / 96,
            bottom: entry::HEIGHT * dpi as i32 / 96,
            ..Default::default()
        };
        AdjustWindowRectExForDpi(&mut size, style, 0, 0, dpi);
        let mut work = RECT::default();
        SystemParametersInfoW(SPI_GETWORKAREA, 0, (&mut work as *mut RECT).cast(), 0);
        let width = (size.right - size.left).min(work.right - work.left);
        let height = (size.bottom - size.top).min(work.bottom - work.top);
        let title: Vec<_> = HOME.encode_utf16().chain([0]).collect();
        let root = CreateWindowExW(
            0,
            CLASS,
            title.as_ptr(),
            style,
            (work.left + work.right - width) / 2,
            (work.top + work.bottom - height) / 2,
            width,
            height,
            null_mut(),
            null_mut(),
            instance,
            null(),
        );
        anyhow::ensure!(!root.is_null());
        let rect = client_rect(root);
        let frame = CreateWindowExW(
            0,
            w!("STATIC"),
            null(),
            WS_CHILD | WS_VISIBLE | WS_CLIPSIBLINGS | WS_CLIPCHILDREN,
            0,
            0,
            rect.right,
            rect.bottom,
            root,
            null_mut(),
            instance,
            null(),
        );
        anyhow::ensure!(!frame.is_null());
        let first = entry::create(root, instance)?;
        DragAcceptFiles(root, 1);
        Ok(Ui {
            root,
            frame,
            first: Cell::new(first),
            profile,
            ctrl: RefCell::default(),
            queue: RefCell::default(),
            session: RefCell::default(),
            started: Cell::default(),
            loaded: Cell::default(),
            wants_help: Cell::default(),
            dialog: Cell::default(),
            closing: Cell::default(),
            failed: Cell::default(),
        })
    }
}

pub fn run(request: Request) -> anyhow::Result<()> {
    let profile = PathBuf::from(env::var_os("LOCALAPPDATA").unwrap_or_default())
        .join("xlfix")
        .join("ExcelWebView2");
    anyhow::ensure!(profile.is_absolute());
    unsafe {
        SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()?;
        let ui = window(profile)?;
        let hwnd = ui.root;
        let first = ui.first.get();
        UI.with(|cell| assert!(cell.set(ui).is_ok()));
        if !matches!(request, Request::External) {
            entry::busy(first);
        }
        ShowWindow(hwnd, SW_SHOW);
        UpdateWindow(hwnd);
        if !matches!(request, Request::External) {
            with_ui(|ui| {
                ui.session.borrow_mut().load(request);
                ui.effects();
                ui.start();
            });
        }
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
            if UI.with(|cell| {
                cell.get()
                    .is_some_and(|ui| entry::keyboard(ui.first.get(), &msg))
            }) {
                continue;
            }
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        CoUninitialize();
    }
    Ok(())
}
