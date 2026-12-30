"""Interactive Windows desktop required. Only address HWNDs owned by our children."""
import ctypes as c
from ctypes import wintypes as w
import csv
import json
import subprocess
import sys
import time
from pathlib import Path

import numpy as np
import psutil
from PIL import Image

LAB = Path(__file__).resolve().parent
TARGET = LAB / 'target'
OUT = LAB / 'results'
BOOK = (LAB / '../../sample/workbook1.xlsx').resolve()
VARIANTS = ['win32', 'femto', 'skia', 'gp']
TITLE = 'xlfix  ·  工作簿诊断'
u, g = c.windll.user32, c.windll.gdi32
u.SetProcessDPIAware()
enum = c.WINFUNCTYPE(w.BOOL, w.HWND, w.LPARAM)
now = time.perf_counter
for fn in (u.GetDC, u.GetDlgItem, u.WindowFromPoint, u.GetAncestor, g.CreateCompatibleDC,
           g.CreateDIBSection, g.SelectObject):
    fn.restype = c.c_void_p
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


def owned(pid, dialog=False):
    found = []
    @enum
    def check(hwnd, _):
        ident = w.DWORD()
        u.GetWindowThreadProcessId(hwnd, c.byref(ident))
        if ident.value == pid and u.IsWindowVisible(hwnd):
            name = c.create_unicode_buffer(256)
            if dialog:
                u.GetClassNameW(hwnd, name, 256)
            else:
                u.GetWindowTextW(hwnd, name, 256)
            if name.value == ('#32770' if dialog else TITLE):
                found.append(hwnd)
                return False
        return True
    u.EnumWindows(check, 0)
    return found[0] if found else None


def wait_for(proc, check, seconds=12):
    end = now() + seconds
    while now() < end:
        item = check()
        if item:
            return item
        if proc.poll() is not None:
            raise RuntimeError(f'unexpected exit {proc.returncode}')
        time.sleep(.002)
    raise TimeoutError(check)


class Capture:
    """Sample the composited desktop at our own unobstructed client rectangle."""
    def __init__(self):
        self.screen = u.GetDC(None)
        self.dc = g.CreateCompatibleDC(self.screen)
        self.buf = c.c_void_p()
        header = (c.c_int32 * 10)(40, 650, -430, 0x200001, 0, 0, 0, 0, 0, 0)
        self.bmp = g.CreateDIBSection(self.screen, header, 0, c.byref(self.buf), None, 0)
        assert self.bmp
        self.prev = g.SelectObject(self.dc, self.bmp)
        self.pixels = np.ctypeslib.as_array((c.c_ubyte * (650*430*4)).from_address(
            self.buf.value)).reshape(430, 650, 4)

    def grab(self, hwnd):
        p = w.POINT()
        if not u.ClientToScreen(hwnd, c.byref(p)):
            return False
        for x, y in [(15,15),(635,15),(15,415),(635,415),(320,215)]:
            if u.GetAncestor(u.WindowFromPoint(w.POINT(p.x+x,p.y+y)), 2) != hwnd:
                position(hwnd)
                return False
        if not g.BitBlt(self.dc, 0, 0, 650, 430, self.screen, p.x, p.y, 0x00CC0020):
            return False
        g.GdiFlush()
        return True

    def ready(self, hwnd, report=False):
        if not self.grab(hwnd):
            return False
        green = self.pixels[:,:,1]
        # Require high contrast ink in the heading, primary button and report,
        # with a white background. A cleared window does not pass.
        return (green[5,5] > 235 and green[358,300] > 235
                and (green[340:343,70:555] < 185).sum() > 400
                and (green[52:92,25:210] < 154).sum() > 100
                and (green[374:399,391:495] < 154).sum() > 40
                and (green[145:(258 if report else 184),37:525] < 154).sum() > 70
                and (not report or (green[183:270,40:500] < 155).sum() > 90))

    def save(self, path):
        Image.fromarray(self.pixels[:,:,2::-1].copy()).save(path)

    def close(self):
        g.SelectObject(self.dc,self.prev)
        g.DeleteObject(self.bmp)
        g.DeleteDC(self.dc)
        u.ReleaseDC(None,self.screen)


def launch(kind, case):
    payload = dict(source="External")
    if case == 'saved':
        payload = dict(source="Saved", path=str(BOOK), dirty=True)
    if case == 'xls':
        payload = dict(source="Saved", path=str(BOOK.with_name('workbook12.xls')), dirty=False)
    if case == 'snapshot':
        payload = dict(source="Snapshot", path=str(BOOK), name='工作簿1')
    if case == 'error':
        payload = dict(source="Saved", path=str(TARGET/'missing.xlsx'), dirty=False)
    request = json.dumps(payload).encode()
    args = [str(TARGET/f'xlfix-{kind}.exe'), '--xlfix-pipe-v1']
    start = now()
    proc = subprocess.Popen(args, stdin=subprocess.PIPE)
    proc.stdin.write(request)
    proc.stdin.close()
    return proc, start


def finish(proc):
    if proc.poll() is None:
        hwnd = owned(proc.pid)
        if hwnd:
            u.PostMessageW(hwnd, 0x10, 0, 0)
        try:
            proc.wait(10)
        except subprocess.TimeoutExpired:
            proc.terminate()
            proc.wait()
            raise RuntimeError('window failed to close')
    assert proc.returncode == 0, proc.returncode


def position(hwnd):
    # Temporary topmost positioning is restricted to this child and does not
    # activate it. The child exits and takes its z-order state with it.
    if not u.SetWindowPos(hwnd,-1,u.GetSystemMetrics(0)-678,18,0,0,0x11):
        raise c.WinError()


def smoke(kinds):
    cap = Capture()
    try:
        for k in kinds:
            proc, t = launch(k, 'external')
            try:
                hwnd = wait_for(proc, lambda:owned(proc.pid))
                position(hwnd)
                r = w.RECT()
                u.GetClientRect(hwnd, c.byref(r))
                print(k, hwnd, r.right, r.bottom, round((now()-t)*1000,1), flush=True)
                time.sleep(.5)
                if cap.grab(hwnd):
                    cap.save(TARGET/f'{k}.png')
                    print('paint',cap.ready(hwnd),flush=True)
                else:
                    print('occluded')
            finally:
                finish(proc)
    finally:
        cap.close()



def click(proc, hwnd):
    # Address only a button in the window launched by this trial. Do not move
    # the user's cursor, inject system input or change the system clipboard.
    child = u.GetDlgItem(hwnd, 100)
    target, x, y = (child,72,20) if child else (hwnd,442,386)
    pos = x | (y << 16)
    start = now()
    for msg, flags in [(0x200,0),(0x201,1),(0x202,0)]:
        if not u.PostMessageW(target, msg, flags, pos):
            raise c.WinError()
    dlg = wait_for(proc, lambda:owned(proc.pid, True))
    latency = now() - start
    u.PostMessageW(dlg, 0x111, 2, 0)
    wait_for(proc, lambda:not owned(proc.pid, True) and u.IsWindowEnabled(hwnd))
    time.sleep(.12)
    return round(1000*latency, 2)


def scroll(cap,proc,hwnd,k):
    before = cap.pixels[153:320,40:530,:3].copy()
    point = w.POINT(200,200)
    u.ClientToScreen(hwnd,c.byref(point))
    dest = u.GetDlgItem(hwnd,13) or hwnd
    for offset in (0,1,2):
        u.PostMessageW(dest,0x200,0,200 + offset | 200 << 16)
        time.sleep(.06)
        u.PostMessageW(dest,0x20a,(-360 & 0xffff)<<16,point.x | point.y<<16)
        time.sleep(.45)
        if cap.grab(hwnd) and np.count_nonzero(before!=cap.pixels[153:320,40:530,:3])>5000:
            cap.save(OUT/f'{k}-scroll.png')
            return
    raise RuntimeError(f'{k}: wheel did not move report')


def trial(cap, k, case, i, mode):
    proc, t = launch(k, case)
    try:
        hwnd = wait_for(proc, lambda:owned(proc.pid))
        visible = now()
        position(hwnd)
        r = w.RECT()
        u.GetClientRect(hwnd, c.byref(r))
        if (r.right,r.bottom) != (650,430):
            raise ValueError(f'bad client size {r.right}x{r.bottom} for {k}')
        wait_for(proc, lambda:cap.ready(hwnd,case!='external'))
        painted = now()
        row = dict(kind=k,case=case,mode=mode,round=i,visible_ms=round(1000*(visible-t),2),
                   painted_ms=round(1000*(painted-t),2),private_mib='',rss_mib='',
                   cpu_ms='',sample_s='',picker_ms='')
        if mode == 'verify':
            time.sleep(.25)
            wait_for(proc,lambda:cap.ready(hwnd,case!='external'))
            cap.save(OUT/f'{k}-{case}.png')
            if case=='external':
                row['picker_ms'] = click(proc, hwnd)
            if case=='saved':
                scroll(cap,proc,hwnd,k)
        elif mode == 'xls':
            time.sleep(.25)
            wait_for(proc,lambda:cap.ready(hwnd,True))
            # Only keep the result heading and counts, no workbook contents.
            Image.fromarray(cap.pixels[:175,:,2::-1].copy()).save(OUT/f'{k}-xls.png')
        elif mode in ('idle','steady'):
            ps = psutil.Process(proc.pid)
            time.sleep(5 if mode=='steady' else .8)
            mem = ps.memory_info()
            row['private_mib'] = round(mem.private / 2**20,2)
            row['rss_mib'] = round(mem.rss / 2**20,2)
            start = now()
            before = sum(ps.cpu_times()[:2])
            time.sleep(16 if mode=='steady' else 3)
            row['cpu_ms'] = round((sum(ps.cpu_times()[:2])-before)*1000,3)
            row['sample_s'] = round(now()-start,4)
        elif mode == 'pick':
            row['picker_ms'] = click(proc, hwnd)
        return row
    finally:
        finish(proc)
        # Leave enough time for the shell closing transition to disappear.
        time.sleep(.16)


def measure(plan, kinds, filename):
    if u.GetDpiForSystem()!=96 or not BOOK.is_file():
        raise RuntimeError('Use a 100% DPI desktop and the local sample workbook.')
    OUT.mkdir(exist_ok=True)
    cap = Capture()
    try:
        with (OUT/filename).open('w',encoding='utf8',newline='') as out:
            writer = None
            for mode,case,n in plan:
                for i in range(n):
                    # Rotate the starting position each round. No concurrent UI runs.
                    order = kinds[i%len(kinds):]+kinds[:i%len(kinds)]
                    for k in order:
                        row = trial(cap,k,case,i,mode)
                        if writer is None:
                            writer = csv.DictWriter(out,fieldnames=list(row))
                            writer.writeheader()
                        writer.writerow(row)
                        out.flush()
                        print(mode,case,i,k,row['painted_ms'],row['picker_ms'],flush=True)
    finally:
        cap.close()


if __name__ == '__main__':
    mode = sys.argv[1]
    kinds = sys.argv[2:] or VARIANTS
    if mode=='smoke':
        smoke(kinds)
    elif mode=='verify':
        measure([('verify',case,1) for case in ['external','saved','snapshot','error']],kinds,'verify.csv')
    elif mode=='xls':
        measure([('xls','xls',1)],kinds,'xls.csv')
    elif mode=='steady':
        measure([('steady','external',1)],kinds,'steady.csv')
    elif mode=='measure':
        measure([('warmup','external',1),('warmup','saved',1),('launch','external',20),
                 ('launch','saved',20),('idle','external',3),('pick','external',5)],kinds,'raw.csv')
    else:
        raise SystemExit('choose smoke, verify, xls, steady or measure')
