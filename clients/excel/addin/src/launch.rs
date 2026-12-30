use crate::{Command, Live, office::Workbook};
use std::{
    fs::{self, File, OpenOptions},
    io::{self, Write},
    os::windows::{
        ffi::{OsStrExt, OsStringExt},
        fs::OpenOptionsExt,
        io::{AsRawHandle, FromRawHandle},
    },
    path::{Path, PathBuf},
    ptr::{null, null_mut},
};
use windows::{
    Win32::System::Com::{CoCreateGuid, IDispatch},
    core::w,
};
use windows_sys::Win32::{
    Foundation::*,
    Storage::FileSystem::FILE_FLAG_DELETE_ON_CLOSE,
    System::{LibraryLoader::*, Pipes::CreatePipe, Threading::*},
};
use xlfix_bridge::{PIPE_ARG, PIPE_BYTES, Request};

const LAUNCH_ERROR: &str =
    "无法启动工作簿修复窗口。请检查安装目录中的 xlfix_desktop.exe 和 Office 子进程策略。";
const BOOK_ERROR: &str = "无法读取当前工作簿。请退出单元格编辑状态，或使用“选择外部文件”。";
const SNAP_ERROR: &str = "Excel 未能生成临时快照。请检查可用空间、文件格式和本机临时目录。";

pub fn run(command: Command, app: &IDispatch) -> Result<(), &'static str> {
    if matches!(command, Command::External) {
        return submit(Request::External, None);
    }
    let book = Workbook::active(app).map_err(|e| {
        if e.code() == windows::Win32::Foundation::E_ACCESSDENIED {
            "受保护视图不支持当前工作簿诊断。"
        } else {
            BOOK_ERROR
        }
    })?;
    let ext = match book.format().map_err(|_| BOOK_ERROR)? {
        51 => "xlsx",
        56 => "xls",
        _ => return Err("当前工作簿的格式暂不支持。仅支持 XLSX 和 Excel 97–2003 XLS。"),
    };
    if matches!(command, Command::Saved) {
        let path = PathBuf::from(book.text(w!("FullName")).map_err(|_| BOOK_ERROR)?);
        if !path.is_absolute()
            || !matches!(path.components().next(), Some(std::path::Component::Prefix(p)) if matches!(p.kind(), std::path::Prefix::Disk(_)))
        {
            return Err("没有可读取的本机已保存版本。可使用“当前编辑快照”。");
        }
        let dirty = !book.flag(w!("Saved")).map_err(|_| BOOK_ERROR)?;
        return submit(Request::Saved { path, dirty }, None);
    }
    if book.flag(w!("HasVBProject")).map_err(|_| BOOK_ERROR)?
        || book.flag(w!("HasPassword")).map_err(|_| BOOK_ERROR)?
        || book.signed().map_err(|_| BOOK_ERROR)?
    {
        return Err("不为含 VBA、数字签名或密码保护的工作簿创建快照。");
    }
    let name = book.text(w!("Name")).map_err(|_| BOOK_ERROR)?;
    let base = std::env::var_os("LOCALAPPDATA").ok_or(SNAP_ERROR)?;
    let dir = PathBuf::from(base).join("xlfix").join("Snapshots");
    if !dir.is_absolute() {
        return Err(SNAP_ERROR);
    }
    fs::create_dir_all(&dir).map_err(|_| SNAP_ERROR)?;
    let uuid = unsafe { CoCreateGuid() }.map_err(|_| SNAP_ERROR)?;
    let path = dir.join(format!("{uuid:?}.{ext}"));
    if path.try_exists().map_err(|_| SNAP_ERROR)? {
        return Err(SNAP_ERROR);
    }
    // Only remove the fresh random name until the kernel owns cleanup.
    let mut pending = Pending(Some(&path));
    book.save_copy(path.to_str().ok_or(SNAP_ERROR)?)
        .map_err(|_| SNAP_ERROR)?;
    let lease = OpenOptions::new()
        .read(true)
        .custom_flags(FILE_FLAG_DELETE_ON_CLOSE)
        .open(&path)
        .map_err(|_| SNAP_ERROR)?;
    pending.0 = None;
    drop(pending);
    submit(Request::Snapshot { path, name }, Some(lease))
}

struct Pending<'a>(Option<&'a Path>);
impl Drop for Pending<'_> {
    fn drop(&mut self) {
        if let Some(path) = self.0 {
            let _ = fs::remove_file(path);
        }
    }
}

// One extra loader reference per queued job. No apartment-bound object leaves the STA.
struct Launch {
    module: usize,
    request: Request,
    lease: Option<File>,
    _live: Live,
}

fn submit(request: Request, lease: Option<File>) -> Result<(), &'static str> {
    fn require_send<T: Send>() {}
    require_send::<Launch>();
    unsafe {
        let mut module = null_mut();
        if GetModuleHandleExW(
            GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS,
            start as *const () as _,
            &mut module,
        ) == 0
        {
            return Err(LAUNCH_ERROR);
        }
        let job = Box::into_raw(Box::new(Launch {
            module: module as usize,
            request,
            lease,
            _live: Live::new(),
        }));
        if TrySubmitThreadpoolCallback(Some(start), job.cast(), null()) == 0 {
            drop(Box::from_raw(job));
            FreeLibrary(module);
            return Err(LAUNCH_ERROR);
        }
    }
    Ok(())
}

unsafe extern "system" fn start(instance: PTP_CALLBACK_INSTANCE, data: *mut std::ffi::c_void) {
    let job = unsafe { Box::from_raw(data.cast::<Launch>()) };
    let module = job.module as HMODULE;
    // FreeLibrary here could unmap the executing instructions. The pool releases after return.
    unsafe {
        FreeLibraryWhenCallbackReturns(instance, module);
    }
    let _ = std::panic::catch_unwind(move || {
        let Launch {
            request,
            lease,
            _live,
            ..
        } = *job;
        if companion(module)
            .and_then(|exe| spawn(&exe, request, lease))
            .is_err()
        {
            crate::warning(LAUNCH_ERROR);
        }
    });
}

fn companion(module: HMODULE) -> io::Result<PathBuf> {
    let mut path = vec![0; 32768];
    // Resolve the DLL, not Excel's executable, working directory or PATH.
    unsafe {
        let n = GetModuleFileNameW(module, path.as_mut_ptr(), path.len() as u32) as usize;
        if n == 0 || n >= path.len() {
            return Err(io::Error::last_os_error());
        }
        Ok(PathBuf::from(std::ffi::OsString::from_wide(&path[..n]))
            .with_file_name("xlfix_desktop.exe"))
    }
}

fn check(ok: i32) -> io::Result<()> {
    if ok == 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

struct Attributes(LPPROC_THREAD_ATTRIBUTE_LIST);
impl Drop for Attributes {
    fn drop(&mut self) {
        unsafe {
            DeleteProcThreadAttributeList(self.0);
        }
    }
}

fn spawn(exe: &Path, request: Request, lease: Option<File>) -> io::Result<()> {
    let bytes = request.encode()?;
    let (mut rx, mut tx) = (null_mut(), null_mut());
    // Fill before launching. The bounded single frame fits the pipe; no reader reply or STA wait.
    let (reader, mut writer) = unsafe {
        check(CreatePipe(&mut rx, &mut tx, null(), PIPE_BYTES as u32))?;
        (File::from_raw_handle(rx), File::from_raw_handle(tx))
    };
    writer.write_all(&bytes)?;
    drop(writer);
    let sink = File::create("NUL")?;
    let mut handles = vec![reader.as_raw_handle(), sink.as_raw_handle()];
    if let Some(file) = lease.as_ref() {
        handles.push(file.as_raw_handle());
    }

    let app: Vec<_> = exe.as_os_str().encode_wide().chain([0]).collect();
    let dir: Vec<_> = exe
        .parent()
        .ok_or(io::ErrorKind::InvalidInput)?
        .as_os_str()
        .encode_wide()
        .chain([0])
        .collect();
    let mut cmd: Vec<_> = format!("\"{}\" {PIPE_ARG}", exe.display())
        .encode_utf16()
        .chain([0])
        .collect();
    // Only stdin, NUL and (for a snapshot) the delete-on-close lease may cross the process boundary.
    unsafe {
        let mut size = 0;
        InitializeProcThreadAttributeList(null_mut(), 1, 0, &mut size);
        if size == 0 {
            return Err(io::Error::last_os_error());
        }
        let mut storage = vec![0usize; size.div_ceil(size_of::<usize>())];
        let ptr = storage.as_mut_ptr().cast();
        check(InitializeProcThreadAttributeList(ptr, 1, 0, &mut size))?;
        let attrs = Attributes(ptr);
        for &handle in &handles {
            check(SetHandleInformation(
                handle,
                HANDLE_FLAG_INHERIT,
                HANDLE_FLAG_INHERIT,
            ))?;
        }
        check(UpdateProcThreadAttribute(
            attrs.0,
            0,
            PROC_THREAD_ATTRIBUTE_HANDLE_LIST as usize,
            handles.as_ptr().cast(),
            size_of_val(handles.as_slice()),
            null_mut(),
            null(),
        ))?;
        let info = STARTUPINFOEXW {
            StartupInfo: STARTUPINFOW {
                cb: size_of::<STARTUPINFOEXW>() as u32,
                dwFlags: STARTF_USESTDHANDLES,
                hStdInput: rx,
                hStdOutput: sink.as_raw_handle(),
                hStdError: sink.as_raw_handle(),
                ..Default::default()
            },
            lpAttributeList: attrs.0,
        };
        let mut process = PROCESS_INFORMATION::default();
        check(CreateProcessW(
            app.as_ptr(),
            cmd.as_mut_ptr(),
            null(),
            null(),
            1,
            EXTENDED_STARTUPINFO_PRESENT,
            null(),
            dir.as_ptr(),
            &info.StartupInfo,
            &mut process,
        ))?;
        CloseHandle(process.hThread);
        CloseHandle(process.hProcess);
    }
    Ok(())
}
