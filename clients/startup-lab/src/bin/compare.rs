//! Portable screen probe for another Windows machine, no dev tools or fixtures.
//! Captures only into memory. Never clicks a control, opens Excel or writes data.
use std::{
    env, io,
    path::{Path, PathBuf},
    process::{Child, Command},
    ptr::null_mut,
    thread::sleep,
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Foundation::*,
    Graphics::Gdi::*,
    UI::{HiDpi::*, WindowsAndMessaging::*},
};
use windows_sys::core::{BOOL, w};

const WIDTH: usize = 990;
const HEIGHT: usize = 500;
const PROGRAMS: [&str; 5] = [
    "01-Slint",
    "02-WebView2",
    "03-Parallel",
    "04-OnDemand",
    "06-Parallel-Software",
];
const LABELS: [&str; 5] = [
    "01  现有 Slint         ",
    "02  直接 WebView2      ",
    "03  原生首屏并行加载   ",
    "04  选文件后加载       ",
    "06  并行加载·软件渲染  ",
];

struct Capture {
    src: HDC,
    dc: HDC,
    bmp: HBITMAP,
    old: HGDIOBJ,
    buf: *const u32,
}

impl Capture {
    fn new() -> Self {
        unsafe {
            let src = GetDC(null_mut());
            let dc = CreateCompatibleDC(src);
            let info = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: WIDTH as i32,
                    biHeight: -(HEIGHT as i32),
                    biPlanes: 1,
                    biBitCount: 32,
                    ..Default::default()
                },
                ..Default::default()
            };
            let mut bits = null_mut();
            let bmp = CreateDIBSection(src, &info, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
            assert!(!bits.is_null());
            let old = SelectObject(dc, bmp);
            Self {
                src,
                dc,
                bmp,
                old,
                buf: bits.cast(),
            }
        }
    }

    fn read(&self, h: HWND, slint: bool) -> (bool, bool) {
        unsafe {
            let mut org = POINT::default();
            let mut rect = RECT::default();
            if ClientToScreen(h, &mut org) == 0 || GetClientRect(h, &mut rect) == 0 {
                return (false, false);
            }
            // Only the upper 500/700 of the window is needed. Accept e.g. 125% DPI.
            let height = rect.bottom * HEIGHT as i32 / 700;
            let width = rect.right;
            for (x, y) in [
                (12, 12),
                (width - 12, 12),
                (12, height - 12),
                (width - 12, height - 12),
                (width / 2, height / 2),
            ] {
                let top = WindowFromPoint(POINT {
                    x: org.x + x,
                    y: org.y + y,
                });
                if top.is_null() || GetAncestor(top, GA_ROOT) != h {
                    return (false, false);
                }
            }
            if StretchBlt(
                self.dc,
                0,
                0,
                WIDTH as i32,
                HEIGHT as i32,
                self.src,
                org.x,
                org.y,
                width,
                height,
                SRCCOPY,
            ) == 0
            {
                return (false, false);
            }
            GdiFlush();
            let pixels = std::slice::from_raw_parts(self.buf, WIDTH * HEIGHT);
            let contrast = |x: usize, y: usize, w: usize, h: usize| {
                let mut lo = 255;
                let mut hi = 0;
                for row in y..y + h {
                    for &v in &pixels[row * WIDTH + x..row * WIDTH + x + w] {
                        let g = (v >> 8) & 255;
                        lo = lo.min(g);
                        hi = hi.max(g);
                    }
                }
                hi - lo >= 95
            };
            let (x, y) = if slint {
                (495usize, 448usize)
            } else {
                (432, 408)
            };
            let mut green = 0;
            for row in y - 17..y + 17 {
                for &color in &pixels[row * WIDTH + x - 69..row * WIDTH + x + 69] {
                    let r = (color >> 16) & 255;
                    let g = (color >> 8) & 255;
                    if r < 125 && g > 75 && g > r {
                        green += 1;
                    }
                }
            }
            let heading = if slint {
                contrast(380, 320, 230, 40)
            } else {
                contrast(350, 108, 270, 36)
            };
            let visible = heading && green > 2750 && contrast(x - 69, y - 17, 138, 34);
            (
                visible,
                visible && (slint || (contrast(866, 18, 31, 30) && contrast(913, 18, 33, 30))),
            )
        }
    }
}
impl Drop for Capture {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.dc, self.old);
            DeleteObject(self.bmp);
            DeleteDC(self.dc);
            ReleaseDC(null_mut(), self.src);
        }
    }
}

struct Find {
    pid: u32,
    hwnd: HWND,
}
unsafe extern "system" fn find_window(hwnd: HWND, data: LPARAM) -> BOOL {
    unsafe {
        let state = &mut *(data as *mut Find);
        let mut pid = 0;
        GetWindowThreadProcessId(hwnd, &mut pid);
        if pid == state.pid && IsWindowVisible(hwnd) != 0 && GetWindow(hwnd, GW_OWNER).is_null() {
            let mut text = [0u16; 65];
            let length = GetWindowTextW(hwnd, text.as_mut_ptr(), 65);
            if length > 0 && String::from_utf16_lossy(&text[..length as usize]).starts_with("xlfix")
            {
                state.hwnd = hwnd;
                return 0;
            }
        }
        1
    }
}

struct Trial {
    proc: Child,
    window: Find,
}

// During a remote desktop session SetWindowPos can succeed while leaving the
// target below the foreground app. Check our own window style and retry without
// activating anything. Capture::read still rejects covered sample points.
fn position(hwnd: HWND) {
    unsafe {
        let mut rect = RECT::default();
        if GetWindowRect(hwnd, &mut rect) == 0 {
            return;
        }
        let left = (GetSystemMetrics(SM_CXSCREEN) - (rect.right - rect.left) - 4).max(0);
        for extra in [0, SWP_NOOWNERZORDER, SWP_ASYNCWINDOWPOS] {
            SetWindowPos(
                hwnd,
                HWND_TOPMOST,
                left,
                0,
                0,
                0,
                SWP_NOACTIVATE | SWP_NOSIZE | extra,
            );
            if GetWindowLongW(hwnd, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST != 0 {
                break;
            }
        }
    }
}
impl Drop for Trial {
    fn drop(&mut self) {
        let hwnd = self.window.hwnd;
        let mut owner = 0;
        unsafe {
            if !hwnd.is_null()
                && GetWindowThreadProcessId(hwnd, &mut owner) != 0
                && owner == self.proc.id()
            {
                PostMessageW(hwnd, WM_CLOSE, 0, 0);
            }
        }
        for _ in 0..300 {
            if self.proc.try_wait().ok().flatten().is_some() {
                return;
            }
            sleep(Duration::from_millis(10));
        }
        // Only this exact child, never a previously running instance.
        let _ = self.proc.kill();
        let _ = self.proc.wait();
    }
}

fn measure(dir: &Path, i: usize, cap: &Capture) -> anyhow::Result<(u64, u64)> {
    let path = dir.join(format!("{}.exe", PROGRAMS[i]));
    let mut cmd = Command::new(path);
    cmd.env(
        "WEBVIEW2_USER_DATA_FOLDER",
        PathBuf::from(
            env::var_os("LOCALAPPDATA").ok_or_else(|| anyhow::anyhow!("未找到本地应用目录"))?,
        )
        .join("xlfix/StartupLab")
        .join(if i == 4 { "probe-sw" } else { "probe" }),
    );
    let start = Instant::now();
    let proc = cmd.spawn()?;
    let window = Find {
        pid: proc.id(),
        hwnd: null_mut(),
    };
    let mut trial = Trial { proc, window };
    let mut button = 0;
    while start.elapsed().as_secs() < 15 {
        anyhow::ensure!(
            trial.proc.try_wait()?.is_none(),
            "测试窗口意外退出。请检查 WebView2 运行时。"
        );
        if trial.window.hwnd.is_null() {
            unsafe {
                EnumWindows(
                    Some(find_window),
                    (&mut trial.window as *mut Find) as LPARAM,
                );
            }
        }
        if !trial.window.hwnd.is_null() {
            let hwnd = trial.window.hwnd;
            if unsafe { GetWindowLongW(hwnd, GWL_EXSTYLE) } as u32 & WS_EX_TOPMOST == 0 {
                position(hwnd);
            }
            let (mut shown, mut complete) = cap.read(hwnd, i == 0);
            // A retained frame from a previous window is not a valid sample.
            if i == 1 && unsafe { GetPropW(hwnd, w!("lab.loaded")) }.is_null() {
                shown = false;
                complete = false;
            }
            if (i == 2 || i == 4) && unsafe { GetPropW(hwnd, w!("lab.handoff")) }.is_null() {
                complete = false;
            }
            let ms = start.elapsed().as_millis() as u64;
            if button == 0 && shown {
                button = ms;
            }
            if complete || (i == 3 && shown) {
                return Ok((button, if i == 3 { 0 } else { ms }));
            }
        }
        sleep(Duration::from_millis(3));
    }
    anyhow::bail!(
        "{} 未识别到首屏。请检查是否遮挡、分辨率过低或缩放过大。",
        PROGRAMS[i]
    )
}

fn median(mut list: Vec<u64>) -> u64 {
    list.sort();
    (list[(list.len() - 1) / 2] + list[list.len() / 2]) / 2
}
fn run(automated: bool) -> anyhow::Result<()> {
    unsafe {
        SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
    let exe = env::current_exe()?;
    let dir = exe.parent().unwrap();
    for id in PROGRAMS {
        anyhow::ensure!(
            dir.join(format!("{id}.exe")).exists(),
            "请先完整解压演示包。缺少 {id}.exe"
        );
    }
    let cap = Capture::new();
    println!("xlfix · 本机启动测速     Windows x64\n");
    println!("依次打开测试程序，检测选择按钮和完整首页。不会读取工作簿或保存画面。");
    println!("测试时请勿操作、移动或遮挡测试窗口。只在解压后的可信目录运行。");
    if !automated {
        println!("\n按回车开始，或关闭此窗口退出。");
        io::stdin().read_line(&mut String::new())?;
    }
    let rounds = if automated { 1 } else { 5 };
    let mut runs = vec![Vec::new(); PROGRAMS.len()];
    for n in 0..=rounds {
        for j in 0..PROGRAMS.len() {
            let i = (n + j) % PROGRAMS.len();
            let (button, full) = measure(dir, i, &cap)?;
            let elapsed = if full == 0 {
                "按需".to_string()
            } else {
                full.to_string()
            };
            println!(
                "第 {} 轮    {}   按钮 {:>5} ms    完整首页 {:>5}",
                n + 1,
                LABELS[i],
                button,
                elapsed
            );
            runs[i].push((button, full));
            sleep(Duration::from_millis(420));
        }
    }
    println!("\n汇总  ·  毫秒          首次按钮   首次完整   复测按钮   复测完整");
    let fmt = |n: u64| {
        if n == 0 {
            "--".to_string()
        } else {
            n.to_string()
        }
    };
    for (i, rows) in runs.iter().enumerate() {
        let button = median(rows[1..].iter().map(|r| r.0).collect());
        let full = median(rows[1..].iter().map(|r| r.1).collect());
        println!(
            "{} {:>6}     {:>6}     {:>6}     {:>6}",
            LABELS[i],
            rows[0].0,
            fmt(rows[0].1),
            button,
            fmt(full)
        );
    }
    println!("\n首次指本轮第一次启动。复测为随后 {rounds} 轮中位数。每次均重新创建进程。");
    println!("04 在选择文件时才启用 WebView2，启动时只提供原生入口。");
    println!("本机简测不包含 Excel、文件选择器和诊断，远程桌面可能影响结果。");
    Ok(())
}

fn main() {
    let automated = env::args().any(|s| s == "--smoke");
    let result = run(automated);
    if let Err(e) = &result {
        eprintln!("{e}");
    }
    if !automated {
        println!("\n按回车退出。");
        let _ = io::stdin().read_line(&mut String::new());
    }
    if result.is_err() {
        std::process::exit(1);
    }
}
