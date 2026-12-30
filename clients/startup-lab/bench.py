"""Windows 11 interactive lab. Only address windows/processes we launched.
Use a dedicated interactive session, 96 DPI. No system input injection.
"""
import ast
import ctypes as c
from ctypes import wintypes as w
import json
import os
from pathlib import Path
import subprocess
import sys
import time

import numpy as np
import psutil
from PIL import Image

LAB = Path(__file__).resolve().parent
OUT = LAB / "out"
FROZEN = OUT / "v021/clients"
BASE = FROZEN / "excel/target/release/xlfix_desktop.exe"
HOST = FROZEN / "startup-lab/target/release/xlfix-startup.exe"
BOOK = LAB.parents[1] / "sample/workbook1.xlsx"
geometry = FROZEN / "startup-lab/out/geometry.rs"
if geometry.exists():
    WIDTH, HEIGHT, *_, BUTTON_X, BUTTON_Y = ast.literal_eval(geometry.read_text())
else:
    # The production comparison does not require rebuilding the research binaries.
    WIDTH, HEIGHT, BUTTON_X, BUTTON_Y = 990, 700, None, None
TAGS = ("window", "start", "env", "controller", "loaded", "painted", "handoff", "clicked", "review")
u, g, k = c.windll.user32, c.windll.gdi32, c.windll.kernel32
u.SetProcessDPIAware()
enum = c.WINFUNCTYPE(w.BOOL, w.HWND, w.LPARAM)
for fn in (u.GetDC, u.GetPropW, u.WindowFromPoint, u.GetAncestor, u.GetDlgItem,
           g.CreateCompatibleDC, g.CreateDIBSection, g.SelectObject):
    fn.restype = c.c_void_p
u.GetPropW.argtypes = [w.HWND, w.LPCWSTR]
u.GetAncestor.argtypes = [w.HWND, w.UINT]
u.GetDlgItem.argtypes = [w.HWND, c.c_int]
u.GetDC.argtypes = [w.HWND]
u.WindowFromPoint.argtypes = [w.POINT]
u.PostMessageW.argtypes = [w.HWND, w.UINT, w.WPARAM, w.LPARAM]
u.SetWindowPos.argtypes = [w.HWND, w.HWND] + [c.c_int]*5
g.CreateCompatibleDC.argtypes = [w.HDC]
g.CreateDIBSection.argtypes = [w.HDC, c.c_void_p, w.UINT, c.c_void_p, w.HANDLE, w.DWORD]
g.SelectObject.argtypes = [w.HDC, w.HANDLE]
g.BitBlt.argtypes = [w.HDC, c.c_int, c.c_int, c.c_int, c.c_int, w.HDC, c.c_int, c.c_int, w.DWORD]
g.DeleteDC.argtypes = [w.HDC]
g.DeleteObject.argtypes = [w.HANDLE]
u.ReleaseDC.argtypes = [w.HWND, w.HDC]
FREQ = c.c_longlong()
k.QueryPerformanceFrequency(c.byref(FREQ))

def now():
    n = c.c_longlong()
    k.QueryPerformanceCounter(c.byref(n))
    return n.value / FREQ.value

def pid_of(h):
    pid = w.DWORD()
    u.GetWindowThreadProcessId(h, c.byref(pid))
    return pid.value

def classname(h):
    name = c.create_unicode_buffer(160)
    u.GetClassNameW(h, name, len(name))
    return name.value

def title(h):
    name = c.create_unicode_buffer(180)
    u.GetWindowTextW(h, name, len(name))
    return name.value

def owned(proc, dialog=False):
    found = []
    @enum
    def check(hwnd, _):
        if u.IsWindowVisible(hwnd) and pid_of(hwnd) == proc.pid:
            if (classname(hwnd) == '#32770' and title(hwnd) == '选择待诊断的工作簿' if dialog
                    else title(hwnd).startswith("xlfix") and classname(hwnd) != '#32770'):
                found.append(hwnd)
                return False
        return True
    u.EnumWindows(check, 0)
    return found[0] if found else None

def wait(proc, fn, timeout=8):
    stop = now() + timeout
    while now() < stop:
        result = fn()
        if result:
            return result
        if proc.poll() is not None:
            raise RuntimeError(f"early exit {proc.returncode}")
        time.sleep(.002)
    raise TimeoutError(str(fn))

def pin(h, *, retry=False):
    # Never activate the target. On some desktops Windows accepts the first
    # repositioning request without actually changing the topmost style.
    for flags in ((0x11, 0x211, 0x4011) if retry else (0x11,)):
        if not u.SetWindowPos(h, -1, u.GetSystemMetrics(0)-WIDTH-20, 14, 0, 0, flags):
            raise c.WinError()
        if u.GetWindowLongW(h, -20) & 8:
            break
    r = w.RECT()
    u.GetClientRect(h, c.byref(r))
    assert (r.right, r.bottom) == (WIDTH, HEIGHT), (r.right, r.bottom)

class Capture:
    def __init__(self):
        self.screen = u.GetDC(None)
        self.dc = g.CreateCompatibleDC(self.screen)
        buf = c.c_void_p()
        hdr = (c.c_int32 * 10)(40, WIDTH, -HEIGHT, 0x200001, 0, 0, 0, 0, 0, 0)
        self.bmp = g.CreateDIBSection(self.screen, hdr, 0, c.byref(buf), None, 0)
        assert self.bmp
        self.prev = g.SelectObject(self.dc, self.bmp)
        self.px = np.ctypeslib.as_array((c.c_ubyte * (WIDTH*HEIGHT*4)).from_address(
            buf.value)).reshape(HEIGHT, WIDTH, 4)

    def grab(self, h):
        p = w.POINT()
        if not u.ClientToScreen(h, c.byref(p)):
            return False
        for x, y in ((12,12), (WIDTH-12,12), (12,HEIGHT-12), (WIDTH-12,HEIGHT-12), (WIDTH//2,HEIGHT//2)):
            if u.GetAncestor(u.WindowFromPoint(w.POINT(p.x+x,p.y+y)), 2) != h:
                return False
        if not g.BitBlt(self.dc, 0, 0, WIDTH, HEIGHT, self.screen, p.x, p.y, 0x00CC0020):
            return False
        g.GdiFlush()
        return True

    def save(self, path):
        Image.fromarray(self.px[:,:,2::-1].copy()).save(path)

    def close(self):
        g.SelectObject(self.dc, self.prev)
        g.DeleteObject(self.bmp)
        g.DeleteDC(self.dc)
        u.ReleaseDC(None,self.screen)

def post(h, msg, wp=0, lp=0):
    if not u.PostMessageW(h, msg, wp, lp):
        raise c.WinError()

def child_processes(proc):
    p = psutil.Process(proc.pid)
    return [p, *p.children(recursive=True)]

def launch(kind, profile, book=None, limited=None, *, executable=None):
    env = os.environ.copy()
    env.pop("XLFIX_LAB_PROFILE",None)
    env["WEBVIEW2_USER_DATA_FOLDER"] = str(profile)
    if executable is not None:
        args = [str(executable)]
    else:
        args = [str(BASE)] if kind == "slint" else [str(HOST), "--"+kind.removesuffix("-sw")]
    if kind.endswith("-sw"):
        args.append("--software")
    request = dict(source="Saved", path=str(book), dirty=False) if book else dict(source="External")
    payload = json.dumps(request).encode()
    args += ["--xlfix-pipe-v1"]
    parent = psutil.Process()
    cpus = parent.cpu_affinity()
    try:
        if limited:
            parent.cpu_affinity(limited)
        si = None
        if executable is not None or env.get("XLFIX_LAB_BACKGROUND"):
            si = subprocess.STARTUPINFO()
            si.dwFlags |= subprocess.STARTF_USESHOWWINDOW
            si.wShowWindow = 4  # SW_SHOWNOACTIVATE
            if executable is None:
                env["XLFIX_LAB_PROFILE"] = str(profile)
        start = now()
        proc = subprocess.Popen(args, stdin=subprocess.PIPE, env=env, startupinfo=si)
        proc.stdin.write(payload)
        proc.stdin.close()
    finally:
        if limited:
            parent.cpu_affinity(cpus)
    return proc, start

def shutdown(proc):
    if proc.poll() is None:
        children = child_processes(proc)[1:]
        dialog = owned(proc, True)
        if dialog:
            post(dialog, 0x111, 2)
            wait(proc, lambda: not owned(proc, True))
        hwnd = owned(proc)
        if hwnd:
            post(hwnd, 0x10)
        try:
            proc.wait(timeout=5)
        except subprocess.TimeoutExpired:
            proc.terminate()
            proc.wait()
            raise RuntimeError("demo did not close")
        _, alive = psutil.wait_procs(children, timeout=6)
        if alive:
            raise RuntimeError(f"runtime did not exit: {len(alive)} left")
    assert proc.returncode == 0, proc.returncode

def marks(h, start):
    result = {}
    for tag in TAGS:
        value = u.GetPropW(h, "lab." + tag)
        if value:
            result[tag] = round((value/FREQ.value - start)*1000, 2)
    return result

def smoke(kinds):
    cap = Capture()
    try:
        for kind in kinds:
            proc, start = launch(kind, OUT / "smoke")
            try:
                h = wait(proc, lambda: owned(proc))
                print(kind, hex(h), classname(h), 'visible', round((now()-start)*1000,1), flush=True)
                pin(h)
                if kind in ("web","fast"):
                    wait(proc, lambda: u.GetPropW(h,"lab.handoff"), timeout=6)
                time.sleep(.45)
                print(marks(h, start), flush=True)
                print([(p.name(),p.cpu_affinity(),round(p.memory_info().private/2**20,1)) for p in child_processes(proc)])
                if not cap.grab(h):
                    raise RuntimeError("window occluded")
                cap.save(OUT / (kind + ".png"))
                print("target", classname(target_at(h, BUTTON_X, BUTTON_Y)), flush=True)
            finally:
                shutdown(proc)
                time.sleep(.25)
    finally:
        cap.close()

def target_at(h, x, y):
    p = w.POINT(x,y)
    u.ClientToScreen(h, c.byref(p))
    t = u.WindowFromPoint(p)
    assert t and u.GetAncestor(t, 2) == h
    return t

if __name__ == "__main__":
    smoke(sys.argv[1:] or ["slint", "web", "fast", "defer"])
