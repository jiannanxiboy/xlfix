use super::*;
use std::ptr::{null, null_mut};

#[test]
fn bg_has_one_launcher_and_keeps_workbook_automation_separate() {
    let xml = roxmltree::Document::parse(RIBBON).unwrap();
    let mut tabs = xml.descendants().filter(|n| n.has_tag_name("tab"));
    let tab = tabs.next().unwrap();
    assert_eq!(tab.attribute("label"), Some("bg"));
    assert!(tabs.next().is_none());
    let controls: Vec<_> = tab.descendants().filter(|n| n.is_element()).collect();
    assert_eq!(controls.len(), 3);
    assert!(controls[1].has_tag_name("group"));
    let button = controls[2];
    assert!(button.has_tag_name("button"));
    assert_eq!(button.attribute("label"), Some("打开 bg"));
    let action = button.attribute("onAction").unwrap();
    assert_eq!(action, "OpenBg");
    assert_eq!(dispid(action), Some(FIRST_COMMAND));
    assert!(matches!(AUTOMATION[0].1, Command::External));
    assert_eq!(dispid("InspectExternal"), dispid("openbg"));
    assert_eq!(dispid("inspectsaved"), Some(FIRST_COMMAND + 1));
    assert_eq!(dispid("InspectSnapshot"), Some(FIRST_COMMAND + 2));
    assert_eq!(dispid("Other"), None);
}

#[test]
fn factory_interfaces_reference_counts_and_disconnect() -> Result<()> {
    // Keep all tests that inspect the DLL-wide object count in one test.
    unsafe {
        assert_eq!(DllCanUnloadNow(), S_OK);
        let mut ptr = null_mut();
        assert_eq!(
            DllGetClassObject(&GUID::zeroed(), &IClassFactory::IID, &mut ptr),
            CLASS_E_CLASSNOTAVAILABLE
        );
        assert!(ptr.is_null());
        assert_eq!(
            DllGetClassObject(&CLASS, &IClassFactory::IID, null_mut()),
            E_POINTER
        );
        DllGetClassObject(&CLASS, &IClassFactory::IID, &mut ptr).ok()?;
        let factory = IClassFactory::from_raw(ptr);
        assert_eq!(DllCanUnloadNow(), S_FALSE);
        factory.LockServer(true)?;
        let dispatch: IDispatch = factory.CreateInstance(None)?;
        let connection: IDTExtensibility2 = dispatch.cast()?;
        let ribbon: IRibbonExtensibility = dispatch.cast()?;
        assert_eq!(
            dispatch.cast::<IUnknown>()?.as_raw(),
            ribbon.cast::<IUnknown>()?.as_raw()
        );
        assert!(dispatch.cast::<IClassFactory>().is_err());
        let mut xml = null();
        ribbon.GetCustomUI(null(), &mut xml).ok()?;
        assert_eq!(BSTR::from_raw(xml).to_string(), RIBBON);
        assert_eq!(ribbon.GetCustomUI(null(), null_mut()), E_POINTER);
        let mut id = 0;
        dispatch.GetIDsOfNames(&GUID::zeroed(), &w!("OpenBg"), 1, 0, &mut id)?;
        assert_eq!(id, FIRST_COMMAND);
        let err = dispatch
            .Invoke(
                id,
                &GUID::zeroed(),
                0,
                DISPATCH_METHOD,
                &DISPPARAMS::default(),
                None,
                None,
                None,
            )
            .unwrap_err();
        assert_eq!(err.code(), DISP_E_BADPARAMCOUNT);
        connection.OnBeginShutdown(null_mut()).ok()?;
        connection.OnDisconnection(0, null_mut()).ok()?;
        factory.LockServer(false)?;
        assert!(factory.LockServer(false).is_err());
        drop((factory, dispatch, connection));
        assert_eq!(DllCanUnloadNow(), S_FALSE);
        drop(ribbon);
        assert_eq!(DllCanUnloadNow(), S_OK);
    }
    Ok(())
}
