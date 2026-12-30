//! The page never receives the path of either picker.
use std::{
    ffi::{OsStr, OsString},
    os::windows::ffi::{OsStrExt, OsStringExt},
    path::{Path, PathBuf},
    ptr::null,
};
use windows_sys::{
    Win32::{
        Foundation::HWND,
        UI::{Controls::Dialogs::*, Shell::ShellExecuteW, WindowsAndMessaging::*},
    },
    core::w,
};

pub fn choose(
    owner: HWND,
    save: Option<(&str, &str, Option<&Path>)>,
) -> Result<Option<PathBuf>, &'static str> {
    let mut file = vec![0u16; 32768];
    let mut ofn = OPENFILENAMEW {
        lStructSize: size_of::<OPENFILENAMEW>() as u32,
        hwndOwner: owner,
        lpstrFile: file.as_mut_ptr(),
        nMaxFile: file.len() as u32,
        nFilterIndex: 1,
        Flags: OFN_NOCHANGEDIR | OFN_PATHMUSTEXIST | OFN_EXPLORER | OFN_DONTADDTORECENT,
        ..Default::default()
    };
    let ok = if let Some((name, format, folder)) = save {
        let stem = Path::new(name)
            .file_stem()
            .unwrap_or(OsStr::new("工作簿"))
            .to_string_lossy();
        let suggested = format!("{stem}_副本.{format}");
        for (out, c) in file.iter_mut().take(32767).zip(suggested.encode_utf16()) {
            *out = c;
        }
        let initial = folder.map(|f| f.as_os_str().encode_wide().chain([0]).collect::<Vec<_>>());
        ofn.lpstrInitialDir = initial.as_ref().map_or(null(), |dir| dir.as_ptr());
        ofn.Flags |= OFN_NOTESTFILECREATE;
        ofn.lpstrTitle = w!("另存副本 · 请选择新文件名");
        (ofn.lpstrFilter, ofn.lpstrDefExt) = if format == "xls" {
            (w!("Excel 97–2003 工作簿 (*.xls)\0*.xls\0"), w!("xls"))
        } else {
            (w!("Excel 工作簿 (*.xlsx)\0*.xlsx\0"), w!("xlsx"))
        };
        unsafe { GetSaveFileNameW(&mut ofn) }
    } else {
        ofn.lpstrTitle = w!("选择待诊断的工作簿");
        ofn.lpstrFilter = w!("Excel 工作簿 (*.xlsx, *.xls)\0*.xlsx;*.xls\0");
        ofn.Flags |= OFN_FILEMUSTEXIST;
        unsafe { GetOpenFileNameW(&mut ofn) }
    };
    if ok == 0 {
        return if unsafe { CommDlgExtendedError() } == 0 {
            Ok(None)
        } else {
            Err("无法打开文件对话框，请重试。")
        };
    }
    let n = file.iter().position(|&u| u == 0).ok_or("文件名过长。")?;
    Ok(Some(PathBuf::from(OsString::from_wide(&file[..n]))))
}

pub fn reveal(owner: HWND, path: &Path) -> bool {
    let Some(dir) = path.parent() else {
        return false;
    };
    let folder: Vec<_> = dir.as_os_str().encode_wide().chain([0]).collect();
    unsafe {
        ShellExecuteW(
            owner,
            w!("explore"),
            folder.as_ptr(),
            null(),
            null(),
            SW_SHOWNORMAL,
        ) as isize
            > 32
    }
}
pub fn error(owner: HWND, text: &str) {
    let message: Vec<_> = text.encode_utf16().chain([0]).collect();
    unsafe {
        MessageBoxW(owner, message.as_ptr(), w!("xlfix"), MB_ICONERROR);
    }
}
