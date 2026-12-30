//! One STA, one local document, no network resources or generic host objects.
use crate::{CANCEL, FAILED, HANDOFF, LOADED, PICK, Ui, client_rect, mark};
use std::{cell::Cell, path::Path};
use webview2_com::{Microsoft::Web::WebView2::Win32::*, *};
use windows::{
    Win32::Foundation::{E_POINTER, HWND, RECT},
    core::{HSTRING, Interface, PCWSTR, PWSTR, Result as WinResult},
};
use windows_sys::{Win32::UI::WindowsAndMessaging::PostMessageW, core::w};

fn read(get: impl FnOnce(*mut PWSTR) -> WinResult<()>) -> WinResult<String> {
    let mut value = PWSTR::null();
    get(&mut value)?;
    Ok(CoTaskMemPWSTR::from(value).to_string())
}

pub fn start(ui: &Ui, folder: &Path) -> WinResult<()> {
    let root = ui.root;
    let frame = ui.frame;
    let profile = HSTRING::from(folder.as_os_str());
    let fail = move || unsafe {
        PostMessageW(root, FAILED, 0, 0);
    };
    let created =
        CreateCoreWebView2EnvironmentCompletedHandler::create(Box::new(move |hr, env| {
            let Some(env) = env.filter(|_| hr.is_ok()) else {
                fail();
                return Ok(());
            };
            mark(root, w!("lab.env"));
            let attached =
                CreateCoreWebView2ControllerCompletedHandler::create(Box::new(move |hr, ctrl| {
                    mark(root, w!("lab.controller"));
                    let ok = hr
                        .and_then(|_| ctrl.ok_or_else(|| E_POINTER.into()))
                        .and_then(|ctrl| attach(root, frame, ctrl));
                    if ok.is_err() {
                        fail();
                    }
                    Ok(())
                }));
            if unsafe { env.CreateCoreWebView2Controller(HWND(frame), &attached) }.is_err() {
                fail();
            }
            Ok(())
        }));
    let options: ICoreWebView2EnvironmentOptions = CoreWebView2EnvironmentOptions::default().into();
    unsafe {
        if ui.software {
            options.SetAdditionalBrowserArguments(windows::core::w!("--disable-gpu"))?;
        }
        CreateCoreWebView2EnvironmentWithOptions(PCWSTR::null(), &profile, &options, &created)
    }
}

pub fn resize(
    ctrl: &ICoreWebView2Controller,
    frame: windows_sys::Win32::Foundation::HWND,
) -> WinResult<()> {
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

fn attach(
    root: windows_sys::Win32::Foundation::HWND,
    frame: windows_sys::Win32::Foundation::HWND,
    ctrl: ICoreWebView2Controller,
) -> WinResult<()> {
    let html = HSTRING::from(include_str!("../out/app.html"));
    unsafe {
        let view = ctrl.CoreWebView2()?;
        ctrl.cast::<ICoreWebView2Controller4>()?
            .SetAllowExternalDrop(false)?;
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
                    // NavigateToString starts with an inline data URL, then reports
                    // about:blank as Source. Disallow all subsequent navigation.
                    let uri = read(|p| args.Uri(p))?;
                    let allow = initial.replace(false)
                        && (uri == "about:blank"
                            || uri.starts_with("data:text/html;charset=utf-8;base64,"));
                    args.SetCancel(!allow)?;
                    if !allow {
                        PostMessageW(root, FAILED, 0, 0);
                    }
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
        view.add_WebMessageReceived(
            &WebMessageReceivedEventHandler::create(Box::new(move |_, args| {
                let Some(args) = args else {
                    return Ok(());
                };
                let origin = read(|p| args.Source(p))?;
                if origin != "about:blank" {
                    return Ok(());
                }
                let cmd = read(|p| args.TryGetWebMessageAsString(p))?;
                // Modal Windows dialogs must run outside of WebView2 callbacks.
                match cmd.as_str() {
                    "loaded" => {
                        mark(root, w!("lab.loaded"));
                        PostMessageW(root, LOADED, 0, 0);
                    }
                    "painted" => {
                        mark(root, w!("lab.painted"));
                        PostMessageW(root, HANDOFF, 1, 0);
                    }
                    "review" => mark(root, w!("lab.review")),
                    "open" => {
                        PostMessageW(root, PICK, 0, 0);
                    }
                    "cancel" => {
                        PostMessageW(root, CANCEL, 0, 0);
                    }
                    _ => (),
                }
                Ok(())
            })),
            &mut token,
        )?;
        resize(&ctrl, frame)?;
        ctrl.SetIsVisible(true)?;
        crate::with_ui(|ui| *ui.ctrl.borrow_mut() = Some(ctrl));
        view.NavigateToString(&html)?;
    }
    Ok(())
}

pub fn send(ctrl: &ICoreWebView2Controller, payload: &str) -> WinResult<()> {
    unsafe {
        let view = ctrl.CoreWebView2()?;
        if read(|p| view.Source(p))? == "about:blank" {
            view.PostWebMessageAsJson(&HSTRING::from(payload))?;
        }
    }
    Ok(())
}
