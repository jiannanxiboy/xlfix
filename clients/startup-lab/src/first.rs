//! A short-lived Win32 picker. Its paint states and hit rectangle are
//! generated from the actual Vue home view by surface.py, never from user data.
use crate::{HANDOFF, PICK, client_rect};
use flate2::read::ZlibDecoder;
use std::{cell::RefCell, io::Read, ptr::null_mut};
use windows_sys::{
    Win32::{
        Foundation::{HWND, LPARAM, LRESULT, WPARAM},
        Graphics::Gdi::*,
        System::Registry::*,
        UI::{Controls::WM_MOUSELEAVE, Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
    },
    core::w,
};

const GEOM: [i32; 8] = include!("../out/geometry.rs");
pub const WIDTH: i32 = GEOM[0];
pub const HEIGHT: i32 = GEOM[1];
pub const CLASS: *const u16 = w!("XlfixFirstPick");

fn dark_theme() -> bool {
    let mut light: u32 = 1;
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
fn decode(state: usize) -> Vec<u8> {
    let bytes: &[u8] = match (dark_theme(), state) {
        (false, 0) => include_bytes!("../out/light.z"),
        (false, 1) => include_bytes!("../out/light-hot.z"),
        (false, _) => include_bytes!("../out/light-busy.z"),
        (true, 0) => include_bytes!("../out/dark.z"),
        (true, 1) => include_bytes!("../out/dark-hot.z"),
        (true, _) => include_bytes!("../out/dark-busy.z"),
    };
    let mut buf = vec![0; (WIDTH * HEIGHT * 4) as usize];
    ZlibDecoder::new(bytes)
        .read_exact(&mut buf)
        .expect("built-in surface");
    buf
}
thread_local! {
    static PIXELS: RefCell<[Option<Vec<u8>>; 3]> = const { RefCell::new([None, None, None]) };
}
pub fn release() {
    PIXELS.with(|s| *s.borrow_mut() = [None, None, None]);
}

pub fn busy(hwnd: HWND) {
    if !hwnd.is_null() {
        unsafe {
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, 2);
            InvalidateRect(hwnd, null_mut(), 0);
        }
    }
}

fn hit(hwnd: HWND, l: LPARAM) -> bool {
    let rect = client_rect(hwnd);
    let x = i32::from(l as i16) * WIDTH / rect.right.max(1);
    let y = i32::from((l >> 16) as i16) * HEIGHT / rect.bottom.max(1);
    (GEOM[2]..GEOM[4]).contains(&x) && (GEOM[3]..GEOM[5]).contains(&y)
}

pub unsafe extern "system" fn proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        let state = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as usize;
        match msg {
            WM_PAINT => {
                let mut ps = PAINTSTRUCT::default();
                let dc = BeginPaint(hwnd, &mut ps);
                let rect = client_rect(hwnd);
                let info = BITMAPINFO {
                    bmiHeader: BITMAPINFOHEADER {
                        biSize: size_of::<BITMAPINFOHEADER>() as u32,
                        biWidth: WIDTH,
                        biHeight: -HEIGHT,
                        biPlanes: 1,
                        biBitCount: 32,
                        ..Default::default()
                    },
                    ..Default::default()
                };
                PIXELS.with(|states| {
                    let mut states = states.borrow_mut();
                    let bits = states[state].get_or_insert_with(|| decode(state));
                    StretchDIBits(
                        dc,
                        0,
                        0,
                        rect.right,
                        rect.bottom,
                        0,
                        0,
                        WIDTH,
                        HEIGHT,
                        bits.as_ptr().cast(),
                        &info,
                        DIB_RGB_COLORS,
                        SRCCOPY,
                    );
                });
                EndPaint(hwnd, &ps);
                0
            }
            WM_MOUSEMOVE | WM_MOUSELEAVE if state != 2 => {
                let hot = msg == WM_MOUSEMOVE && hit(hwnd, l);
                if SetWindowLongPtrW(hwnd, GWLP_USERDATA, hot as isize) != hot as isize {
                    if hot {
                        TrackMouseEvent(&mut TRACKMOUSEEVENT {
                            cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                            dwFlags: TME_LEAVE,
                            hwndTrack: hwnd,
                            dwHoverTime: 0,
                        });
                    }
                    InvalidateRect(hwnd, null_mut(), 0);
                }
                if hot {
                    SetCursor(LoadCursorW(null_mut(), IDC_HAND));
                }
                0
            }
            WM_LBUTTONDOWN if state != 2 && hit(hwnd, l) => {
                SetCapture(hwnd);
                0
            }
            WM_LBUTTONUP if GetCapture() == hwnd => {
                ReleaseCapture();
                if hit(hwnd, l) {
                    PostMessageW(GetParent(hwnd), PICK, 0, 0);
                }
                PostMessageW(GetParent(hwnd), HANDOFF, 0, 0);
                0
            }
            WM_CAPTURECHANGED => {
                PostMessageW(GetParent(hwnd), HANDOFF, 0, 0);
                0
            }
            WM_KEYDOWN if w == VK_RETURN as usize || w == VK_SPACE as usize => {
                PostMessageW(GetParent(hwnd), PICK, 0, 0);
                0
            }
            _ => DefWindowProcW(hwnd, msg, w, l),
        }
    }
}
