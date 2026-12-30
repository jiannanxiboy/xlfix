//! The only Office object model calls. All references stay on Excel's STA.
use windows::{
    Win32::{
        Foundation::DISP_E_TYPEMISMATCH,
        System::{
            Com::*,
            Variant::{VARIANT, VT_BSTR, VT_DISPATCH, VT_EMPTY, VT_NULL},
        },
    },
    core::*,
};

const LCID: u32 = 0x409;
const PROPERTY_PUT: i32 = -3;

fn call(
    target: &IDispatch,
    name: PCWSTR,
    kind: DISPATCH_FLAGS,
    args: &mut [VARIANT],
) -> Result<VARIANT> {
    let mut id = 0;
    let mut put = PROPERTY_PUT;
    let mut params = DISPPARAMS {
        cArgs: args.len() as u32,
        rgvarg: args.as_mut_ptr(),
        ..Default::default()
    };
    if kind == DISPATCH_PROPERTYPUT {
        params.rgdispidNamedArgs = &mut put;
        params.cNamedArgs = 1;
    }
    let mut out = VARIANT::default();
    unsafe {
        target.GetIDsOfNames(&GUID::zeroed(), &name, 1, LCID, &mut id)?;
        target.Invoke(
            id,
            &GUID::zeroed(),
            LCID,
            kind,
            &params,
            Some(&mut out),
            None,
            None,
        )?;
    }
    Ok(out)
}

pub fn expose(instance: &IDispatch, dispatch: Option<IDispatch>) -> Result<()> {
    let value = dispatch.map(VARIANT::from).unwrap_or_else(|| {
        let mut null = VARIANT::default();
        // A null IDispatch, not a missing optional property.
        unsafe {
            (*null.Anonymous.Anonymous).vt = VT_DISPATCH;
        }
        null
    });
    call(instance, w!("Object"), DISPATCH_PROPERTYPUT, &mut [value])?;
    Ok(())
}

pub struct Workbook(IDispatch);

impl Workbook {
    pub fn active(app: &IDispatch) -> Result<Self> {
        // In Protected View, ActiveWorkbook can refer to an unrelated normal window.
        let view = call(
            app,
            w!("ActiveProtectedViewWindow"),
            DISPATCH_PROPERTYGET,
            &mut [],
        )?;
        let normal = match view.vt() {
            VT_EMPTY | VT_NULL => true,
            VT_DISPATCH => unsafe { view.Anonymous.Anonymous.Anonymous.pdispVal.is_none() },
            _ => false,
        };
        if !normal {
            return Err(windows::Win32::Foundation::E_ACCESSDENIED.into());
        }
        let value = call(app, w!("ActiveWorkbook"), DISPATCH_PROPERTYGET, &mut [])?;
        IDispatch::try_from(&value).map(Self)
    }

    pub fn text(&self, name: PCWSTR) -> Result<String> {
        let v = call(&self.0, name, DISPATCH_PROPERTYGET, &mut [])?;
        if v.vt() != VT_BSTR {
            return Err(DISP_E_TYPEMISMATCH.into());
        }
        // The VARIANT owns the BSTR. Copy before VariantClear.
        Ok(unsafe { v.Anonymous.Anonymous.Anonymous.bstrVal.to_string() })
    }

    pub fn flag(&self, name: PCWSTR) -> Result<bool> {
        bool::try_from(&call(&self.0, name, DISPATCH_PROPERTYGET, &mut [])?)
    }

    pub fn format(&self) -> Result<i32> {
        i32::try_from(&call(
            &self.0,
            w!("FileFormat"),
            DISPATCH_PROPERTYGET,
            &mut [],
        )?)
    }

    pub fn signed(&self) -> Result<bool> {
        let signatures = call(&self.0, w!("Signatures"), DISPATCH_PROPERTYGET, &mut [])?;
        let set = IDispatch::try_from(&signatures)?;
        Ok(i32::try_from(&call(&set, w!("Count"), DISPATCH_PROPERTYGET, &mut [])?)? > 0)
    }

    pub fn save_copy(&self, path: &str) -> Result<()> {
        call(
            &self.0,
            w!("SaveCopyAs"),
            DISPATCH_METHOD,
            &mut [path.into()],
        )?;
        Ok(())
    }
}
