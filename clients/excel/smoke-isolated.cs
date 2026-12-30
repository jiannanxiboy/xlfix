// Load the exact release DLL in this short-lived PowerShell STA. Office's
// connection container is the only stand-in. Excel.Application is a separate,
// empty instance. No registry updates, COMAddIns or existing books are touched.
using System;
using System.Runtime.InteropServices;

[ComVisible(true), ClassInterface(ClassInterfaceType.AutoDispatch)]
public sealed class SmokeSlot {
    public object Object { get; set; }
}

public static class IsolatedAddin {
    [ComImport, Guid("00000001-0000-0000-C000-000000000046"),
     InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
    interface IClassFactory {
        void CreateInstance(IntPtr outer, ref Guid iid, [MarshalAs(UnmanagedType.Interface)] out object value);
        void LockServer([MarshalAs(UnmanagedType.Bool)] bool locked);
    }
    [ComImport, Guid("B65AD801-ABAF-11D0-BB8B-00A0C90F2744"),
     InterfaceType(ComInterfaceType.InterfaceIsDual)]
    interface IConnection {
        void OnConnection([MarshalAs(UnmanagedType.IDispatch)] object app, int mode,
                          [MarshalAs(UnmanagedType.IDispatch)] object instance, IntPtr custom);
        void OnDisconnection(int mode, IntPtr custom);
    }
    [UnmanagedFunctionPointer(CallingConvention.StdCall)]
    delegate int GetClass(ref Guid clsid, ref Guid iid, [MarshalAs(UnmanagedType.Interface)] out IClassFactory factory);

    public static object Connect(string dll, object app) {
        // Keep the module mapped until process exit, including asynchronous launches.
        IntPtr module = NativeLibrary.Load(dll);
        var getClass = Marshal.GetDelegateForFunctionPointer<GetClass>(NativeLibrary.GetExport(module, "DllGetClassObject"));
        Guid id = new Guid("A28AAFC0-9F8B-484A-A9AE-C51C60CC6484");
        Guid factoryId = typeof(IClassFactory).GUID;
        IClassFactory factory;
        Marshal.ThrowExceptionForHR(getClass(ref id, ref factoryId, out factory));
        Guid iid = typeof(IConnection).GUID;
        object addin;
        factory.CreateInstance(IntPtr.Zero, ref iid, out addin);
        ((IConnection)addin).OnConnection(app, 1, new SmokeSlot(), IntPtr.Zero);
        return addin;
    }
    public static void Disconnect(object addin) {
        ((IConnection)addin).OnDisconnection(1, IntPtr.Zero);
    }
}
