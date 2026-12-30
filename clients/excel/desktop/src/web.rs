//! A single local document on the window's STA. There is no general-purpose
//! script execution, filesystem binding or HTTP service.
use crate::{FAILED, client_rect, post, protocol::Command, with_ui};
use std::{
    cell::Cell,
    path::{Path, PathBuf},
};
use webview2_com::{Microsoft::Web::WebView2::Win32::*, *};
use windows::{
    Win32::Foundation::{E_POINTER, HWND, RECT},
    core::{HSTRING, Interface, PCWSTR, PWSTR, Result},
};
use windows_sys::Win32::Foundation::HWND as Handle;

pub type Controller = ICoreWebView2Controller;
const PAGE: &str = include_str!(concat!(env!("OUT_DIR"), "/desktop.html"));

fn read(get: impl FnOnce(*mut PWSTR) -> Result<()>) -> Result<String> {
    let mut value = PWSTR::null();
    get(&mut value)?;
    Ok(CoTaskMemPWSTR::from(value).to_string())
}

// Accept the file object supplied by WebView2. Paths cannot be supplied via
// JSON, including for synthetic JS File objects without a local backing file.
fn dropped(args: &ICoreWebView2WebMessageReceivedEventArgs) -> Result<Option<PathBuf>> {
    unsafe {
        let objects = args
            .cast::<ICoreWebView2WebMessageReceivedEventArgs2>()?
            .AdditionalObjects()?;
        let mut count = 0;
        objects.Count(&mut count)?;
        if count != 1 {
            return Ok(None);
        }
        let file = objects.GetValueAtIndex(0)?.cast::<ICoreWebView2File>()?;
        let path = read(|p| file.Path(p))?;
        Ok(Some(PathBuf::from(path)))
    }
}

pub fn start(root: Handle, frame: Handle, folder: &Path) -> Result<()> {
    let profile = HSTRING::from(folder.as_os_str());
    let created =
        CreateCoreWebView2EnvironmentCompletedHandler::create(Box::new(move |hr, env| {
            let Some(env) = env.filter(|_| hr.is_ok()) else {
                post(root, FAILED);
                return Ok(());
            };
            let attached =
                CreateCoreWebView2ControllerCompletedHandler::create(Box::new(move |hr, ctrl| {
                    let result = hr
                        .and_then(|_| ctrl.ok_or_else(|| E_POINTER.into()))
                        .and_then(|ctrl| attach(root, frame, ctrl));
                    if result.is_err() {
                        post(root, FAILED);
                    }
                    Ok(())
                }));
            if unsafe { env.CreateCoreWebView2Controller(HWND(frame), &attached) }.is_err() {
                post(root, FAILED);
            }
            Ok(())
        }));
    let options: ICoreWebView2EnvironmentOptions = CoreWebView2EnvironmentOptions::default().into();
    unsafe {
        CreateCoreWebView2EnvironmentWithOptions(PCWSTR::null(), &profile, &options, &created)
    }
}

pub fn resize(ctrl: &Controller, frame: Handle) -> Result<()> {
    let size = client_rect(frame);
    unsafe {
        ctrl.SetBounds(RECT {
            left: 0,
            top: 0,
            right: size.right,
            bottom: size.bottom,
        })
    }
}

fn attach(root: Handle, frame: Handle, ctrl: Controller) -> Result<()> {
    unsafe {
        let view = ctrl.CoreWebView2()?;
        ctrl.cast::<ICoreWebView2Controller4>()?
            .SetAllowExternalDrop(true)?;
        let settings = view.Settings()?;
        settings.SetAreDevToolsEnabled(false)?;
        settings.SetAreDefaultContextMenusEnabled(false)?;
        settings.SetIsStatusBarEnabled(false)?;
        settings.SetAreDefaultScriptDialogsEnabled(false)?;
        settings.SetAreHostObjectsAllowed(false)?;
        settings
            .cast::<ICoreWebView2Settings3>()?
            .SetAreBrowserAcceleratorKeysEnabled(false)?;
        let mut token = 0;
        let initial = Cell::new(true);
        view.add_NavigationStarting(
            &NavigationStartingEventHandler::create(Box::new(move |_, args| {
                if let Some(args) = args {
                    // NavigateToString uses an inline URL and reports about:blank as Source.
                    let uri = read(|p| args.Uri(p))?;
                    let allow = initial.replace(false)
                        && (uri == "about:blank"
                            || uri.starts_with("data:text/html;charset=utf-8;base64,"));
                    args.SetCancel(!allow)?;
                }
                Ok(())
            })),
            &mut token,
        )?;
        view.add_NewWindowRequested(
            &NewWindowRequestedEventHandler::create(Box::new(|_, args| {
                if let Some(args) = args {
                    args.SetHandled(true)?;
                }
                Ok(())
            })),
            &mut token,
        )?;
        view.add_PermissionRequested(
            &PermissionRequestedEventHandler::create(Box::new(|_, args| {
                if let Some(args) = args {
                    args.SetState(COREWEBVIEW2_PERMISSION_STATE_DENY)?;
                }
                Ok(())
            })),
            &mut token,
        )?;
        view.cast::<ICoreWebView2_4>()?.add_DownloadStarting(
            &DownloadStartingEventHandler::create(Box::new(|_, args| {
                if let Some(args) = args {
                    args.SetCancel(true)?;
                    args.SetHandled(true)?;
                }
                Ok(())
            })),
            &mut token,
        )?;
        view.add_ProcessFailed(
            &ProcessFailedEventHandler::create(Box::new(move |_, args| {
                if let Some(args) = args {
                    let mut kind = COREWEBVIEW2_PROCESS_FAILED_KIND::default();
                    args.ProcessFailedKind(&mut kind)?;
                    if matches!(
                        kind,
                        COREWEBVIEW2_PROCESS_FAILED_KIND_BROWSER_PROCESS_EXITED
                            | COREWEBVIEW2_PROCESS_FAILED_KIND_RENDER_PROCESS_EXITED
                    ) {
                        post(root, FAILED);
                    }
                }
                Ok(())
            })),
            &mut token,
        )?;
        view.add_WebMessageReceived(
            &WebMessageReceivedEventHandler::create(Box::new(move |_, args| {
                let Some(args) = args else { return Ok(()) };
                if read(|p| args.Source(p))? != "about:blank" {
                    return Ok(());
                }
                let text = read(|p| args.WebMessageAsJson(p))?;
                if let Some(command) = Command::parse(&text) {
                    let path = if matches!(command, Command::Drop {}) {
                        dropped(&args).ok().flatten()
                    } else {
                        None
                    };
                    // Modal Windows dialogs must run outside WebView2 callbacks.
                    with_ui(|ui| ui.enqueue(command, path));
                } else {
                    post(root, FAILED);
                }
                Ok(())
            })),
            &mut token,
        )?;
        resize(&ctrl, frame)?;
        ctrl.SetIsVisible(true)?;
        with_ui(|ui| *ui.ctrl.borrow_mut() = Some(ctrl));
        view.NavigateToString(&HSTRING::from(PAGE))?;
    }
    Ok(())
}

pub fn focus(ctrl: &Controller) {
    unsafe {
        let _ = ctrl.MoveFocus(COREWEBVIEW2_MOVE_FOCUS_REASON_PROGRAMMATIC);
    }
}
pub fn send(ctrl: &Controller, payload: &str) -> Result<()> {
    unsafe {
        let view = ctrl.CoreWebView2()?;
        if read(|p| view.Source(p))? == "about:blank" {
            view.PostWebMessageAsJson(&HSTRING::from(payload))?;
        }
    }
    Ok(())
}
