//! Apartment-threaded Excel add-in. No engine, window loop or persistent worker in this DLL.
#![allow(non_snake_case)]

mod launch;
mod office;
#[cfg(test)]
mod tests;

use std::{
    cell::{Cell, RefCell},
    ffi::c_void,
    panic::{AssertUnwindSafe, catch_unwind},
    sync::atomic::{AtomicUsize, Ordering::SeqCst},
};
use windows::{
    Win32::{
        Foundation::*,
        System::{Com::*, Variant::VARIANT},
        UI::WindowsAndMessaging::*,
    },
    core::*,
};

const CLASS: GUID = GUID::from_u128(0xa28aafc0_9f8b_484a_a9ae_c51c60cc6484);
const RIBBON: &str = include_str!("ribbon.xml");
#[derive(Clone, Copy)]
enum Command {
    External,
    Saved,
    Snapshot,
}
// Keep existing automation names and DISPIDs independent of the Ribbon layout.
const AUTOMATION: [(&str, Command); 3] = [
    ("InspectExternal", Command::External),
    ("InspectSaved", Command::Saved),
    ("InspectSnapshot", Command::Snapshot),
];
const CUSTOM_UI: i32 = 1;
const FIRST_COMMAND: i32 = 101;
static OBJECTS: AtomicUsize = AtomicUsize::new(0);
static LOCKS: AtomicUsize = AtomicUsize::new(0);

struct Live;
impl Live {
    fn new() -> Self {
        OBJECTS.fetch_add(1, SeqCst);
        Self
    }
}
impl Drop for Live {
    fn drop(&mut self) {
        OBJECTS.fetch_sub(1, SeqCst);
    }
}

fn boundary<T>(f: impl FnOnce() -> Result<T>) -> Result<T> {
    catch_unwind(AssertUnwindSafe(f)).unwrap_or_else(|_| Err(E_UNEXPECTED.into()))
}

fn warning(message: &str) {
    unsafe {
        MessageBoxW(
            None,
            &HSTRING::from(message),
            w!("bg · 工作簿修复"),
            MB_OK | MB_ICONWARNING,
        );
    }
}

#[unsafe(no_mangle)]
extern "system" fn DllCanUnloadNow() -> HRESULT {
    if OBJECTS.load(SeqCst) == 0 && LOCKS.load(SeqCst) == 0 {
        S_OK
    } else {
        S_FALSE
    }
}

#[unsafe(no_mangle)]
unsafe extern "system" fn DllGetClassObject(
    clsid: *const GUID,
    iid: *const GUID,
    out: *mut *mut c_void,
) -> HRESULT {
    boundary(|| unsafe {
        if out.is_null() {
            return Err(E_POINTER.into());
        }
        out.write(std::ptr::null_mut());
        if clsid.is_null() || iid.is_null() {
            return Err(E_POINTER.into());
        }
        if *clsid != CLASS {
            return Err(CLASS_E_CLASSNOTAVAILABLE.into());
        }
        let f: IClassFactory = Factory { _live: Live::new() }.into();
        f.query(iid, out).ok()
    })
    .into()
}

#[implement(IClassFactory)]
struct Factory {
    _live: Live,
}

impl IClassFactory_Impl for Factory_Impl {
    fn CreateInstance(
        &self,
        outer: Ref<IUnknown>,
        iid: *const GUID,
        out: *mut *mut c_void,
    ) -> Result<()> {
        boundary(|| unsafe {
            if out.is_null() {
                return Err(E_POINTER.into());
            }
            out.write(std::ptr::null_mut());
            if iid.is_null() {
                return Err(E_POINTER.into());
            }
            if !outer.is_null() {
                return Err(CLASS_E_NOAGGREGATION.into());
            }
            let obj: IDispatch = Addin {
                connection: RefCell::new(None),
                busy: Cell::new(false),
                _live: Live::new(),
            }
            .into();
            obj.query(iid, out).ok()
        })
    }
    fn LockServer(&self, lock: BOOL) -> Result<()> {
        if lock.as_bool() {
            LOCKS.fetch_add(1, SeqCst);
        } else {
            LOCKS
                .try_update(SeqCst, SeqCst, |n| n.checked_sub(1))
                .map_err(|_| Error::from_hresult(E_UNEXPECTED))?;
        }
        Ok(())
    }
}

// MSADDNDR and MSO dual interfaces in type library order. Office owns incoming pointers.
#[interface("B65AD801-ABAF-11D0-BB8B-00A0C90F2744")]
unsafe trait IDTExtensibility2: IDispatch {
    fn OnConnection(
        &self,
        app: *mut c_void,
        mode: i32,
        instance: *mut c_void,
        custom: *mut *mut SAFEARRAY,
    ) -> HRESULT;
    fn OnDisconnection(&self, mode: i32, custom: *mut *mut SAFEARRAY) -> HRESULT;
    fn OnAddInsUpdate(&self, custom: *mut *mut SAFEARRAY) -> HRESULT;
    fn OnStartupComplete(&self, custom: *mut *mut SAFEARRAY) -> HRESULT;
    fn OnBeginShutdown(&self, custom: *mut *mut SAFEARRAY) -> HRESULT;
}

#[interface("000C0396-0000-0000-C000-000000000046")]
unsafe trait IRibbonExtensibility: IDispatch {
    fn GetCustomUI(&self, id: *const u16, xml: *mut *const u16) -> HRESULT;
}

struct Connection {
    app: IDispatch,
    instance: IDispatch,
}

#[implement(IDispatch, IDTExtensibility2, IRibbonExtensibility, Agile = false)]
struct Addin {
    connection: RefCell<Option<Connection>>,
    busy: Cell<bool>,
    _live: Live,
}

impl Addin {
    fn disconnect(&self) {
        let old = self.connection.take();
        if let Some(old) = old {
            let _ = office::expose(&old.instance, None);
        }
    }

    fn execute(&self, command: Command) -> Result<()> {
        let app = self
            .connection
            .borrow()
            .as_ref()
            .ok_or(E_UNEXPECTED)?
            .app
            .clone();
        if self.busy.replace(true) {
            return Ok(());
        }
        struct Reset<'a>(&'a Cell<bool>);
        impl Drop for Reset<'_> {
            fn drop(&mut self) {
                self.0.set(false);
            }
        }
        let _reset = Reset(&self.busy);
        if let Err(message) = launch::run(command, &app) {
            warning(message);
        }
        Ok(())
    }
}

impl IDTExtensibility2_Impl for Addin_Impl {
    unsafe fn OnConnection(
        &self,
        app: *mut c_void,
        _: i32,
        instance: *mut c_void,
        _: *mut *mut SAFEARRAY,
    ) -> HRESULT {
        boundary(|| unsafe {
            let app = IDispatch::from_raw_borrowed(&app).ok_or(E_POINTER)?.clone();
            let instance = IDispatch::from_raw_borrowed(&instance)
                .ok_or(E_POINTER)?
                .clone();
            self.disconnect();
            self.connection.replace(Some(Connection {
                app,
                instance: instance.clone(),
            }));
            // The automation path and Office's Ribbon both invoke the same dispatch table.
            let _ = office::expose(&instance, Some(self.to_interface::<IDispatch>()));
            Ok(())
        })
        .into()
    }
    unsafe fn OnDisconnection(&self, _: i32, _: *mut *mut SAFEARRAY) -> HRESULT {
        boundary(|| {
            self.disconnect();
            Ok(())
        })
        .into()
    }
    unsafe fn OnAddInsUpdate(&self, _: *mut *mut SAFEARRAY) -> HRESULT {
        S_OK
    }
    unsafe fn OnStartupComplete(&self, _: *mut *mut SAFEARRAY) -> HRESULT {
        S_OK
    }
    unsafe fn OnBeginShutdown(&self, _: *mut *mut SAFEARRAY) -> HRESULT {
        boundary(|| {
            self.disconnect();
            Ok(())
        })
        .into()
    }
}

impl IRibbonExtensibility_Impl for Addin_Impl {
    unsafe fn GetCustomUI(&self, _: *const u16, xml: *mut *const u16) -> HRESULT {
        boundary(|| {
            if xml.is_null() {
                return Err(E_POINTER.into());
            }
            unsafe {
                xml.write(BSTR::from(RIBBON).into_raw());
            }
            Ok(())
        })
        .into()
    }
}

fn dispid(name: &str) -> Option<i32> {
    if name.eq_ignore_ascii_case("GetCustomUI") {
        return Some(CUSTOM_UI);
    }
    // Opening the client must never implicitly export or read the active workbook.
    let name = if name.eq_ignore_ascii_case("OpenBg") {
        "InspectExternal"
    } else {
        name
    };
    AUTOMATION
        .iter()
        .position(|(n, _)| n.eq_ignore_ascii_case(name))
        .map(|n| n as i32 + FIRST_COMMAND)
}

impl IDispatch_Impl for Addin_Impl {
    fn GetTypeInfoCount(&self) -> Result<u32> {
        Ok(0)
    }
    fn GetTypeInfo(&self, _: u32, _: u32) -> Result<ITypeInfo> {
        Err(DISP_E_BADINDEX.into())
    }
    fn GetIDsOfNames(
        &self,
        _: *const GUID,
        names: *const PCWSTR,
        count: u32,
        _: u32,
        ids: *mut i32,
    ) -> Result<()> {
        boundary(|| unsafe {
            if ids.is_null() || names.is_null() || count == 0 || (*names).is_null() {
                return Err(E_POINTER.into());
            }
            for i in 0..count as usize {
                ids.add(i).write(-1);
            }
            let name = (*names)
                .to_string()
                .map_err(|_| Error::from_hresult(DISP_E_UNKNOWNNAME))?;
            ids.write(dispid(&name).ok_or(DISP_E_UNKNOWNNAME)?);
            if count > 1 {
                return Err(DISP_E_UNKNOWNNAME.into());
            }
            Ok(())
        })
    }
    fn Invoke(
        &self,
        id: i32,
        _: *const GUID,
        _: u32,
        flags: DISPATCH_FLAGS,
        params: *const DISPPARAMS,
        result: *mut VARIANT,
        _: *mut EXCEPINFO,
        _: *mut u32,
    ) -> Result<()> {
        boundary(|| {
            if !flags.contains(DISPATCH_METHOD) {
                return Err(DISP_E_MEMBERNOTFOUND.into());
            }
            let args = unsafe { params.as_ref() }.ok_or(E_POINTER)?;
            if args.cNamedArgs != 0 {
                return Err(DISP_E_NONAMEDARGS.into());
            }
            if args.cArgs != 1 {
                return Err(DISP_E_BADPARAMCOUNT.into());
            }
            let value = if id == CUSTOM_UI {
                VARIANT::from(RIBBON)
            } else {
                let command = id
                    .checked_sub(FIRST_COMMAND)
                    .and_then(|i| AUTOMATION.get(i as usize))
                    .ok_or(DISP_E_MEMBERNOTFOUND)?
                    .1;
                self.execute(command)?;
                VARIANT::default()
            };
            if !result.is_null() {
                unsafe {
                    result.write(value);
                }
            }
            Ok(())
        })
    }
}
