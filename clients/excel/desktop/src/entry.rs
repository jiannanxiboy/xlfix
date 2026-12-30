//! The first picker is a real Win32 surface. The image table, button positions
//! and drop target are generated at build time from the shared Vue entry.
//! This window owns no workbook state and is destroyed after the first web paint.
use crate::{HELP, PICK, THEME, client_rect, post};
use flate2::read::ZlibDecoder;
use std::{
    cell::RefCell,
    io::Read,
    ptr::{null, null_mut},
};
use windows_sys::{
    Win32::{
        Foundation::*,
        Graphics::Gdi::*,
        System::Registry::*,
        UI::{
            Controls::{
                CDDS_PREPAINT, CDIS_FOCUS, CDIS_HOT, CDIS_SELECTED, CDRF_SKIPDEFAULT,
                NM_CUSTOMDRAW, NMCUSTOMDRAW, NMHDR, WM_MOUSELEAVE,
            },
            Input::KeyboardAndMouse::*,
            WindowsAndMessaging::*,
        },
    },
    core::w,
};

include!(concat!(env!("OUT_DIR"), "/entry.rs"));
pub const CLASS: *const u16 = w!("XlfixPicker");
const CHOOSE: i32 = 1;
const HELP_BUTTON: i32 = 2;
const THEME_BUTTON: i32 = 3;
const BUSY: isize = 2;

pub fn system_dark() -> bool {
    let mut light = 1u32;
    let mut size = size_of::<u32>() as u32;
    unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            w!("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize"),
            w!("AppsUseLightTheme"),
            RRF_RT_REG_DWORD,
            null_mut(),
            (&mut light as *mut u32).cast(),
            &mut size,
        );
    }
    light == 0
}

thread_local! {
    static CACHE: RefCell<[Option<Vec<u8>>; 12]> = const { RefCell::new([const { None }; 12]) };
}

fn blit(hwnd: HWND, dc: HDC, offset: POINT, state: usize) {
    let size = client_rect(hwnd);
    let scale = if size.right > WIDTH || size.bottom > HEIGHT {
        2
    } else {
        1
    };
    let (w, h) = (WIDTH * scale, HEIGHT * scale);
    let index = 6 * (scale as usize - 1) + 3 * usize::from(dark(hwnd)) + state;
    let info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: w,
            biHeight: -h,
            biPlanes: 1,
            biBitCount: 32,
            ..Default::default()
        },
        ..Default::default()
    };
    CACHE.with_borrow_mut(|cache| {
        let bits = cache[index].get_or_insert_with(|| {
            let mut buf = vec![0; (w * h * 4) as usize];
            ZlibDecoder::new(PIXELS[index])
                .read_exact(&mut buf)
                .expect("built-in surface");
            buf
        });
        unsafe {
            if size.right != w || size.bottom != h {
                SetStretchBltMode(dc, HALFTONE);
                SetBrushOrgEx(dc, 0, 0, null_mut());
            }
            StretchDIBits(
                dc,
                -offset.x,
                -offset.y,
                size.right,
                size.bottom,
                0,
                0,
                w,
                h,
                bits.as_ptr().cast(),
                &info,
                DIB_RGB_COLORS,
                SRCCOPY,
            );
        }
    });
}

fn target(hwnd: HWND, index: usize) -> RECT {
    let r = client_rect(hwnd);
    let [left, top, right, bottom] = TARGETS[index];
    let x = |n| (n * r.right + WIDTH / 2) / WIDTH;
    let y = |n| (n * r.bottom + HEIGHT / 2) / HEIGHT;
    RECT {
        left: x(left),
        top: y(top),
        right: x(right),
        bottom: y(bottom),
    }
}

fn hit(hwnd: HWND, pos: LPARAM) -> bool {
    let r = target(hwnd, 0);
    (r.left..r.right).contains(&i32::from(pos as i16))
        && (r.top..r.bottom).contains(&i32::from((pos >> 16) as i16))
}

fn label(dark: bool, id: i32) -> *const u16 {
    LABELS[usize::from(dark)][id as usize].as_ptr()
}

pub fn create(parent: HWND, instance: HINSTANCE) -> anyhow::Result<HWND> {
    let rect = client_rect(parent);
    unsafe {
        let dark = system_dark();
        let hwnd = CreateWindowExW(
            WS_EX_CONTROLPARENT,
            CLASS,
            label(dark, 0),
            WS_CHILD | WS_VISIBLE | WS_CLIPSIBLINGS | WS_CLIPCHILDREN,
            0,
            0,
            rect.right,
            rect.bottom,
            parent,
            null_mut(),
            instance,
            null(),
        );
        anyhow::ensure!(!hwnd.is_null());
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, (dark as isize) << 2);
        for id in CHOOSE..=THEME_BUTTON {
            let r = target(hwnd, id as usize);
            let button = CreateWindowExW(
                0,
                w!("BUTTON"),
                label(dark, id),
                WS_VISIBLE | WS_CHILD | WS_TABSTOP | BS_PUSHBUTTON as u32,
                r.left,
                r.top,
                r.right - r.left,
                r.bottom - r.top,
                hwnd,
                id as HMENU,
                instance,
                null(),
            );
            anyhow::ensure!(!button.is_null());
        }
        SetWindowPos(
            hwnd,
            HWND_TOP,
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
        );
        Ok(hwnd)
    }
}

pub fn dark(hwnd: HWND) -> bool {
    unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) & 4 != 0 }
}
fn state(hwnd: HWND) -> isize {
    unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) & 3 }
}

pub fn toggle(hwnd: HWND) {
    unsafe {
        SetWindowLongPtrW(
            hwnd,
            GWLP_USERDATA,
            GetWindowLongPtrW(hwnd, GWLP_USERDATA) ^ 4,
        );
        SetWindowTextW(
            GetDlgItem(hwnd, THEME_BUTTON),
            label(dark(hwnd), THEME_BUTTON),
        );
        RedrawWindow(hwnd, null(), null_mut(), RDW_INVALIDATE | RDW_ALLCHILDREN);
    }
}

pub fn busy(hwnd: HWND) {
    if hwnd.is_null() {
        return;
    }
    unsafe {
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, ((dark(hwnd) as isize) << 2) | BUSY);
        for id in CHOOSE..=THEME_BUTTON {
            ShowWindow(GetDlgItem(hwnd, id), SW_HIDE);
        }
        InvalidateRect(hwnd, null(), 0);
    }
}

pub fn keyboard(hwnd: HWND, msg: &MSG) -> bool {
    if hwnd.is_null() || state(hwnd) == BUSY || msg.message != WM_KEYDOWN {
        return false;
    }
    unsafe {
        let key = msg.wParam as u16;
        if key == VK_TAB {
            let current = GetFocus();
            let start = if IsChild(hwnd, current) != 0 {
                current
            } else {
                null_mut()
            };
            let prev = GetKeyState(VK_SHIFT as i32) < 0;
            SetFocus(GetNextDlgTabItem(hwnd, start, prev as i32));
            return true;
        }
        if key == VK_RETURN || (key == VK_SPACE && IsChild(hwnd, GetFocus()) == 0) {
            let target = GetDlgCtrlID(GetFocus());
            post(GetParent(hwnd), action(target));
            return true;
        }
    }
    false
}

fn action(id: i32) -> u32 {
    match id {
        HELP_BUTTON => HELP,
        THEME_BUTTON => THEME,
        _ => PICK,
    }
}

pub unsafe extern "system" fn proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        match msg {
            WM_PAINT => {
                let mut ps = PAINTSTRUCT::default();
                let dc = BeginPaint(hwnd, &mut ps);
                blit(hwnd, dc, POINT::default(), state(hwnd) as usize);
                EndPaint(hwnd, &ps);
            }
            WM_NOTIFY if l != 0 && (*(l as *const NMHDR)).code == NM_CUSTOMDRAW => {
                let draw = &*(l as *const NMCUSTOMDRAW);
                let id = draw.hdr.idFrom as i32;
                if draw.dwDrawStage != CDDS_PREPAINT || !(CHOOSE..=THEME_BUTTON).contains(&id) {
                    return 0;
                }
                let r = target(hwnd, id as usize);
                let hot = id == CHOOSE && draw.uItemState & (CDIS_SELECTED | CDIS_HOT) != 0;
                blit(
                    hwnd,
                    draw.hdc,
                    POINT {
                        x: r.left,
                        y: r.top,
                    },
                    hot as usize,
                );
                if draw.uItemState & CDIS_FOCUS != 0 {
                    DrawFocusRect(draw.hdc, &draw.rc);
                }
                return CDRF_SKIPDEFAULT as isize;
            }
            WM_COMMAND if state(hwnd) != BUSY && w >> 16 == BN_CLICKED as usize => {
                post(GetParent(hwnd), action(w as i32))
            }
            WM_SIZE => {
                for id in CHOOSE..=THEME_BUTTON {
                    let child = GetDlgItem(hwnd, id);
                    if !child.is_null() {
                        let r = target(hwnd, id as usize);
                        MoveWindow(child, r.left, r.top, r.right - r.left, r.bottom - r.top, 1);
                    }
                }
            }
            WM_MOUSEMOVE | WM_MOUSELEAVE if state(hwnd) != BUSY => {
                let hot = msg == WM_MOUSEMOVE && hit(hwnd, l);
                if hot {
                    SetCursor(LoadCursorW(null_mut(), IDC_HAND));
                    if state(hwnd) == 0 {
                        TrackMouseEvent(&mut TRACKMOUSEEVENT {
                            cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                            dwFlags: TME_LEAVE,
                            hwndTrack: hwnd,
                            dwHoverTime: 0,
                        });
                    }
                }
                if state(hwnd) != hot as isize {
                    SetWindowLongPtrW(
                        hwnd,
                        GWLP_USERDATA,
                        ((dark(hwnd) as isize) << 2) | hot as isize,
                    );
                    InvalidateRect(hwnd, null(), 0);
                }
            }
            WM_LBUTTONDOWN if state(hwnd) != BUSY && hit(hwnd, l) => {
                SetCapture(hwnd);
            }
            WM_LBUTTONUP if GetCapture() == hwnd => {
                ReleaseCapture();
                if state(hwnd) != BUSY && hit(hwnd, l) {
                    post(GetParent(hwnd), PICK);
                }
            }
            WM_DESTROY => CACHE.with_borrow_mut(|cache| cache.fill_with(|| None)),
            _ => return DefWindowProcW(hwnd, msg, w, l),
        }
        0
    }
}
