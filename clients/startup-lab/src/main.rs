#![windows_subsystem = "windows"]

mod diagnosis;
mod first;
// The rest of the production adapter includes the write path. The demo only uses Source.
#[allow(dead_code)]
#[path = "../../excel/desktop/src/storage.rs"]
mod storage;
mod web;

use diagnosis::{Task, pick};
use std::{
    cell::{Cell, OnceCell, RefCell},
    env, io,
    path::PathBuf,
    ptr::{null, null_mut},
};
use webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2Controller;
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize};
use windows_sys::{
    Win32::{
        Foundation::*,
        Graphics::Gdi::*,
        System::{LibraryLoader::GetModuleHandleW, Performance::QueryPerformanceCounter},
        UI::{HiDpi::*, Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
    },
    core::w,
};
use xlfix_bridge::{PIPE_ARG, Request};

const SIGNAL: u32 = WM_APP + 1;
const PICK: u32 = WM_APP + 2;
const HANDOFF: u32 = WM_APP + 3;
const CANCEL: u32 = WM_APP + 4;
const FAILED: u32 = WM_APP + 5;
const START: u32 = WM_APP + 6;
const LOADED: u32 = WM_APP + 7;
const CLASS: *const u16 = w!("XlfixStartupLab");
#[derive(Copy, Clone, PartialEq)]
enum Mode {
    Web,
    Fast,
    Deferred,
}

struct Ui {
    root: HWND,
    frame: HWND,
    first: Cell<HWND>,
    ctrl: RefCell<Option<ICoreWebView2Controller>>,
    task: RefCell<Option<Task>>,
    profile: PathBuf,
    loading: Cell<bool>,
    loaded: Cell<bool>,
    ready: Cell<bool>,
    dialog: Cell<bool>,
    bench: bool,
    software: bool,
}
thread_local! {static UI: OnceCell<Ui> = const { OnceCell::new() };}
fn with_ui(f: impl FnOnce(&Ui)) {
    UI.with(|cell| {
        if let Some(ui) = cell.get() {
            f(ui);
        }
    })
}

fn mark(hwnd: HWND, name: *const u16) {
    unsafe {
        let mut ticks = 0;
        QueryPerformanceCounter(&mut ticks);
        SetPropW(hwnd, name, ticks as HANDLE);
    }
}
fn client_rect(hwnd: HWND) -> RECT {
    let mut r = RECT::default();
    unsafe {
        GetClientRect(hwnd, &mut r);
    }
    r
}
fn post(hwnd: HWND, msg: u32) {
    unsafe {
        PostMessageW(hwnd, msg, 0, 0);
    }
}

impl Ui {
    fn start(&self) {
        if self.loading.replace(true) {
            return;
        }
        mark(self.root, w!("lab.start"));
        unsafe {
            SetTimer(self.root, 1, 15000, None);
        }
        if web::start(self, &self.profile).is_err() {
            post(self.root, FAILED);
        }
    }
    fn scan(&self, path: PathBuf) {
        first::busy(self.first.get());
        self.start();
        match Task::start(self.root, path) {
            Ok(job) => *self.task.borrow_mut() = Some(job),
            Err(_) => post(self.root, FAILED),
        }
    }
    fn open(&self) {
        if !self.ready.get() && self.task.borrow().is_some() {
            return;
        }
        if self.dialog.replace(true) {
            return;
        }
        mark(self.root, w!("lab.clicked"));
        // Give the shell dialog priority on slow machines. Only begin loading
        // the deferred WebView after the dialog is visible.
        if !self.loading.get() {
            unsafe {
                SetTimer(self.root, 2, 32, None);
            }
        }
        let path = pick(self.root);
        unsafe {
            KillTimer(self.root, 2);
        }
        self.dialog.set(false);
        match path {
            Ok(Some(path)) => self.scan(path),
            Err(()) => self.send(r#"{"type":"error","code":"READ"}"#),
            Ok(None) => (),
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
    fn drain(&self) {
        if !self.loaded.get() {
            return;
        }
        let messages: Vec<_> = self
            .task
            .borrow()
            .iter()
            .flat_map(|task| task.messages.try_iter())
            .collect();
        for msg in messages {
            self.send(&msg);
        }
    }
    fn handoff(&self) {
        if !self.ready.get() {
            return;
        }
        unsafe {
            let first = self.first.get();
            if !first.is_null() {
                if GetCapture() == first {
                    return;
                }
                self.first.set(null_mut());
                DestroyWindow(first);
                first::release();
            }
            KillTimer(self.root, 1);
        }
        mark(self.root, w!("lab.handoff"));
        self.drain();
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
}

unsafe extern "system" fn proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        match msg {
            WM_SIZE => with_ui(Ui::resize),
            WM_ENTERSIZEMOVE => with_ui(|ui| {
                if !ui.loading.get() {
                    post(hwnd, START);
                }
            }),
            WM_GETMINMAXINFO => {
                let sizes = &mut *(l as *mut MINMAXINFO);
                sizes.ptMinTrackSize = POINT { x: 540, y: 530 };
            }
            WM_KEYDOWN if w == VK_RETURN as usize || w == VK_SPACE as usize => with_ui(|ui| {
                if !ui.ready.get() {
                    post(hwnd, PICK);
                }
            }),
            WM_CLOSE => {
                DestroyWindow(hwnd);
            }
            WM_DESTROY => {
                with_ui(|ui| {
                    ui.task.borrow_mut().take();
                    let ctrl = ui.ctrl.borrow_mut().take();
                    if let Some(ctrl) = ctrl {
                        let _ = ctrl.Close();
                    }
                });
                PostQuitMessage(0);
            }
            WM_TIMER if w == 1 => {
                KillTimer(hwnd, 1);
                post(hwnd, FAILED);
            }
            WM_TIMER if w == 2 => {
                let popup = GetLastActivePopup(hwnd);
                if popup != hwnd && IsWindowVisible(popup) != 0 {
                    KillTimer(hwnd, 2);
                    post(hwnd, START);
                }
            }
            FAILED => {
                with_ui(|ui| {
                    if !ui.bench {
                        MessageBoxW(
                            hwnd,
                            w!("无法初始化本地演示页面，请确认已安装 WebView2 运行时。"),
                            w!("xlfix · 启动演示"),
                            MB_ICONERROR,
                        );
                    }
                });
                PostQuitMessage(3);
            }
            START => with_ui(Ui::start),
            LOADED => with_ui(|ui| {
                ui.loaded.set(true);
                ui.drain();
            }),
            PICK => with_ui(Ui::open),
            SIGNAL => with_ui(Ui::drain),
            CANCEL => with_ui(|ui| {
                ui.task.borrow_mut().take();
            }),
            HANDOFF => with_ui(|ui| {
                if w == 1 {
                    ui.ready.set(true);
                }
                ui.handoff();
            }),
            _ => return DefWindowProcW(hwnd, msg, w, l),
        }
    }
    0
}

fn window(mode: Mode, bench: bool, profile: PathBuf, software: bool) -> anyhow::Result<Ui> {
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
            lpfnWndProc: Some(first::proc),
            lpszClassName: first::CLASS,
            style: CS_HREDRAW | CS_VREDRAW,
            ..class
        };
        anyhow::ensure!(RegisterClassW(&class) != 0 && RegisterClassW(&cover) != 0);
        let dpi = GetDpiForSystem();
        let style = WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN;
        let mut size = RECT {
            left: 0,
            top: 0,
            right: first::WIDTH * dpi as i32 / 96,
            bottom: first::HEIGHT * dpi as i32 / 96,
        };
        AdjustWindowRectExForDpi(&mut size, style, 0, 0, dpi);
        let width = size.right - size.left;
        let height = size.bottom - size.top;
        let title = match mode {
            Mode::Web => w!("xlfix · WebView2 直接启动 · 只读演示"),
            Mode::Fast => w!("xlfix · 原生首屏 + WebView2 · 只读演示"),
            Mode::Deferred => w!("xlfix · 选择时加载 WebView2 · 只读演示"),
        };
        let root = CreateWindowExW(
            0,
            CLASS,
            title,
            style,
            ((GetSystemMetrics(SM_CXSCREEN) - width) / 2).max(0),
            ((GetSystemMetrics(SM_CYSCREEN) - height) / 2).max(0),
            width,
            height,
            null_mut(),
            null_mut(),
            instance,
            null(),
        );
        anyhow::ensure!(!root.is_null());
        mark(root, w!("lab.window"));
        let rect = client_rect(root);
        let child = |class| {
            CreateWindowExW(
                0,
                class,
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
            )
        };
        let frame = child(w!("STATIC"));
        anyhow::ensure!(!frame.is_null());
        let first = if mode == Mode::Web {
            null_mut()
        } else {
            let h = child(first::CLASS);
            anyhow::ensure!(!h.is_null());
            SetWindowPos(
                h,
                HWND_TOP,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
            );
            h
        };
        Ok(Ui {
            root,
            frame,
            first: Cell::new(first),
            ctrl: RefCell::default(),
            task: RefCell::default(),
            loading: Cell::new(false),
            loaded: Cell::new(false),
            ready: Cell::new(false),
            dialog: Cell::new(false),
            profile,
            bench,
            software,
        })
    }
}

fn run() -> anyhow::Result<i32> {
    let exe = env::current_exe()?;
    let stem = exe.file_stem().and_then(|s| s.to_str());
    let mut software = matches!(stem, Some("05-OnDemand-Software" | "06-Parallel-Software"));
    let mut mode = match stem {
        Some("02-WebView2") => Mode::Web,
        Some("04-OnDemand" | "05-OnDemand-Software") => Mode::Deferred,
        _ => Mode::Fast,
    };
    let mut input = None;
    for arg in env::args().skip(1) {
        match arg.as_str() {
            "--web" => mode = Mode::Web,
            "--fast" => mode = Mode::Fast,
            "--defer" => mode = Mode::Deferred,
            "--software" => software = true,
            PIPE_ARG => match Request::read(io::stdin().lock())? {
                Request::External => (),
                Request::Saved { path, .. } => input = Some(path),
                Request::Snapshot { .. } => anyhow::bail!("snapshot not supported"),
            },
            _ => anyhow::bail!("unknown option"),
        }
    }
    let bench = env::var_os("XLFIX_LAB_PROFILE").is_some();
    let profile = env::var_os("XLFIX_LAB_PROFILE")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            PathBuf::from(env::var_os("LOCALAPPDATA").unwrap_or_default())
                .join("xlfix")
                .join("StartupLab")
                .join(if software { "software" } else { "default" })
        });
    anyhow::ensure!(profile.is_absolute());
    unsafe {
        SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()?;
        let ui = window(
            if input.is_some() { Mode::Web } else { mode },
            bench,
            profile,
            software,
        )?;
        let hwnd = ui.root;
        UI.with(|cell| assert!(cell.set(ui).is_ok()));
        ShowWindow(hwnd, if bench { SW_SHOWNOACTIVATE } else { SW_SHOW });
        UpdateWindow(hwnd);
        if let Some(path) = input {
            with_ui(|ui| ui.scan(path));
        } else if mode != Mode::Deferred {
            post(hwnd, START);
        }
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        CoUninitialize();
        Ok(msg.wParam as i32)
    }
}

fn main() {
    std::process::exit(run().unwrap_or(2));
}
