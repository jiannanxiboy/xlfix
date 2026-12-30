"""Compare the archived 0.2.1 Slint window and the WebView2 prototype, one at a time."""
import argparse
import csv
import os
from pathlib import Path
import platform
import sys
import tempfile
import time

import numpy as np
import psutil
from bench import (
    BASE, BOOK, BUTTON_X, BUTTON_Y, HOST, OUT, TAGS, Capture, c, child_processes, classname,
    k, launch, marks, now, owned, pin, post, shutdown, target_at, title, u, w, wait,
)

KINDS = ["slint", "web", "web-sw", "fast", "fast-sw", "defer", "defer-sw"]
CASES = ("home", "fresh", "flow", "saved", "idle", "quick", "reopen", "display")
u.SendMessageW.argtypes = [w.HWND, w.UINT, w.WPARAM, c.c_wchar_p]
u.SendMessageTimeoutW.argtypes = [w.HWND, w.UINT, w.WPARAM, w.LPARAM, w.UINT, w.UINT, c.POINTER(c.c_size_t)]

class Obstructed(Exception):
    """Another surface owns a sample point. Never accept its pixels."""

def require_own_screen(cap, h, check):
    if not cap.grab(h):
        raise Obstructed()
    return check(cap.px)

def efficiency_cores():
    length = w.DWORD()
    data = c.create_string_buffer(65536)
    if not k.GetSystemCpuSetInformation(data, len(data), c.byref(length), None, 0):
        raise c.WinError()
    classes = {}
    pos = 0
    while pos < length.value:
        entry = data.raw[pos:pos+32]
        if int.from_bytes(entry[4:8], 'little') == 0 and entry[12:14] == b'\0\0':
            logical, physical, efficiency = entry[14], entry[15], entry[18]
            if logical in psutil.Process().cpu_affinity():
                classes.setdefault(efficiency, {})[physical] = logical
        pos += int.from_bytes(entry[:4], 'little')
    cores = sorted(classes[min(classes)].values())[-2:]
    assert len(cores) == 2, "Two available physical cores required"
    return cores

def elapsed(start):
    return round(1000 * (now() - start), 2)

def contrast(a):
    return np.ptp(a) >= 95 and np.std(a) > 12

def home(frame, slint):
    # Real large green button *with text*, plus an independently placed heading.
    # The primary action is not at the same location in both designs.
    x,y = (495,448) if slint else (BUTTON_X, BUTTON_Y)
    bgr = frame[y-17:y+17, x-69:x+69, :3]
    mask = (bgr[:,:,1] > 75) & (bgr[:,:,2] < 125) & (bgr[:,:,1] > bgr[:,:,2])
    if np.count_nonzero(mask) < 2900 or not contrast(bgr[:,:,1]):
        return False
    heading = frame[320:360,380:610,1] if slint else frame[108:144,350:620,1]
    return contrast(heading)

def full(frame):
    # Help and theme buttons exist only when Vue actually owns the surface.
    return contrast(frame[20:45,869:896,1]) and contrast(frame[20:45,916:943,1])

def report(frame, slint):
    if slint:
        return (contrast(frame[180:209,300:390,1]) and contrast(frame[231:264,302:450,1])
                and np.count_nonzero(frame[640:664,803:848,2] < 42) > 500)
    # workbook1 has three preselected repair rows at known positions.
    # Text contrast alone can match a background application during DWM transitions.
    for y in (238,302,366):
        area = frame[y-8:y+8,110:126,:3]
        if np.count_nonzero((area[:,:,1] > 90) & (area[:,:,2] < 100) & (area[:,:,0] > 55)) < 104:
            return False
    return (contrast(frame[170:198,87:194,1]) and contrast(frame[223:252,105:245,1])
            and contrast(frame[288:315,105:260,1]) and contrast(frame[349:382,105:250,1]))

def click(h, slint):
    x,y = (495,448) if slint else (BUTTON_X, BUTTON_Y)
    t = target_at(h, x,y)
    name = classname(t)
    assert name in ("Window Class", "Chrome_RenderWidgetHostHWND", "XlfixFirstPick"), name
    p = w.POINT(x,y)
    u.ClientToScreen(h, c.byref(p))
    u.ScreenToClient(t, c.byref(p))
    when = now()
    for msg, flags in ((0x200,0),(0x201,1),(0x202,0)):
        post(t, msg, flags, p.x|(p.y<<16))
    return name, when

def measure_flow(proc, h, start, row, kind, cap, delay):
    slint = kind == "slint"
    row['target'], clicked = click(h, slint)
    dlg = wait(proc, lambda: owned(proc, True))
    row['dialog_ms'] = elapsed(start)
    row['click_to_dialog_ms'] = elapsed(clicked)
    # Visible is not necessarily responsive. Wait for the standard filename
    # control, the OK button and an actual response from this dialog's UI thread.
    def responsive():
        field = u.GetDlgItem(dlg, 1148)
        ack = c.c_size_t()
        if field and u.GetDlgItem(dlg, 1) and u.SendMessageTimeoutW(dlg, 0, 0, 0, 2, 15, c.byref(ack)):
            return field
        return None
    edit = wait(proc, responsive)
    row['responsive_ms'] = elapsed(start)
    time.sleep(delay)
    assert dlg == owned(proc, True) and classname(edit) == 'ComboBoxEx32'
    assert u.SendMessageW(edit, 0xc, 0, str(BOOK))
    confirmed = now()
    post(dlg, 0x111, 1)
    wait(proc, lambda: not owned(proc, True))
    row["dismiss_ms"] = elapsed(confirmed)
    see_report(proc, h, cap, slint)
    row["confirm_to_report_ms"] = elapsed(confirmed)
    row["total_ms"] = elapsed(start)

def see_report(proc, h, cap, slint):
    if slint:
        wait(proc, lambda: "诊断完成" in title(h))
    else:
        wait(proc, lambda: u.GetPropW(h,"lab.loaded"))
    # Allow the dialog's close animation and our window to settle.
    begin = now()
    def probe():
        if cap.grab(h):
            return report(cap.px,slint)
        if elapsed(begin)>550:
            raise Obstructed()
        return False
    wait(proc,probe,timeout=12)

def metrics(proc, row, affinity):
    private = rss = n = 0
    for p in child_processes(proc):
        try:
            info = p.memory_info()
            cpus = p.cpu_affinity()
        except psutil.NoSuchProcess:
            continue
        if affinity:
            assert set(cpus) <= set(affinity), (p.name(), cpus)
        private += info.private
        rss += info.rss
        n += 1
    row["processes"] = n
    row["private_mib"] = round(private/2**20, 2)
    row["rss_sum_mib"] = round(rss/2**20, 2)

def trial(cap, kind, case, profile, affinity, i):
    slint = kind == "slint"
    deferred = kind.startswith("defer")
    row = dict(kind=kind, case=case, cpu="two" if affinity else "all", round=i)
    proc, start = launch(kind, profile, BOOK if case == "saved" else None, affinity)
    try:
        h = wait(proc, lambda: owned(proc))
        row["visible_ms"] = elapsed(start)
        pin(h, retry=case == "display")
        if case == "saved":
            see_report(proc, h, cap, slint)
            row["total_ms"] = elapsed(start)
        else:
            def ready():
                try:
                    return require_own_screen(cap,h,lambda a:home(a,slint))
                except Obstructed:
                    if elapsed(start) - row["visible_ms"] > 240:
                        raise
                    if case == "display" and not u.GetWindowLongW(h, -20) & 8:
                        pin(h, retry=True)
                    return False
            wait(proc, ready)
            row["button_ms"] = elapsed(start)
            if case in ("flow","quick"):
                measure_flow(proc, h, start, row, kind, cap, 1.5 if case=="flow" else .1)
            elif not deferred:
                if not slint:
                    row["gap_frames"] = 0
                    def app_visible():
                        if not cap.grab(h):
                            return False
                        if not home(cap.px, False):
                            row["gap_frames"] += 1
                            return False
                        return full(cap.px)
                    if not full(cap.px):
                        wait(proc, app_visible)
                row["full_ms"] = elapsed(start)
            if case == "idle":
                time.sleep(1.0)
                if deferred:
                    assert "start" not in marks(h,start)
            if case == "reopen":
                # Deliberately keep the idle process alive for this upper bound
                # on the benefit of caching. Do not equate this with cold launch.
                assert not deferred
                time.sleep(.4)
                u.ShowWindow(h, 0)
                try:
                    wait(proc, lambda: not u.IsWindowVisible(h))
                    time.sleep(1)
                finally:
                    reopen = now()
                    u.ShowWindow(h, 4)
                wait(proc, lambda: cap.grab(h) and home(cap.px,slint) and (slint or full(cap.px)))
                row["total_ms"] = elapsed(reopen)
        metrics(proc, row, affinity)
        if not slint:
            row.update({"internal_"+key+"_ms": v for key,v in marks(h,start).items()})
            assert row["processes"] >= 4 or (deferred and case in ("home","idle","fresh")), row
        return row
    finally:
        shutdown(proc)
        time.sleep(.21)

def guard():
    # Do not continue opening file pickers if a person starts using the desktop.
    last = (c.c_uint*2)(8,0)
    while u.GetLastInputInfo(c.byref(last)) and (k.GetTickCount()-last[1]) % 2**32 < 2200:
        time.sleep(.5)

def measure():
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("file", type=Path)
    ap.add_argument("--case", choices=CASES, default="home")
    ap.add_argument("--kinds", nargs='+', choices=KINDS, default=KINDS)
    ap.add_argument("--cpu", nargs='+', choices=["all", "two"], default=["all","two"])
    ap.add_argument("--rounds", type=int, default=1)
    ap.add_argument("--warm", type=int, default=0)
    args = ap.parse_args()
    if args.case == "display":
        # Match the original home series and normal launches in the same time
        # window. Rotate the four treatments rather than doing two batches.
        args.kinds = [k + suffix for k in args.kinds for suffix in ("", "-bg")]
    assert u.GetDpiForSystem() == 96 and u.GetSystemMetrics(0)>=1060 and u.GetSystemMetrics(1)>=800
    assert BASE.is_file() and HOST.is_file()
    if args.case in ("saved","flow","quick"):
        assert BOOK.is_file()
    cores = efficiency_cores()
    args.file.parent.mkdir(parents=True, exist_ok=True)
    print(platform.platform(), "CPU test",cores, flush=True)
    cap = Capture()
    try:
        with args.file.open("x", encoding="utf8",newline="") as out:
            cols = ("kind case cpu round visible_ms button_ms full_ms gap_frames target dialog_ms "
                    "click_to_dialog_ms responsive_ms dismiss_ms confirm_to_report_ms total_ms processes "
                    "private_mib rss_sum_mib").split() + ["internal_"+k+"_ms" for k in TAGS]
            writer = csv.DictWriter(out, fieldnames=cols)
            writer.writeheader()
            for i in range(-args.warm, args.rounds):
                rotation = i % len(args.kinds)
                order = args.kinds[rotation:] + args.kinds[:rotation]
                for cpu in (args.cpu if i % 2 == 0 else args.cpu[::-1]):
                    for label in (order if cpu == args.cpu[0] else order[::-1]):
                        kind = label.removesuffix("-bg")
                        if args.case == "home" or label.endswith("-bg"):
                            os.environ["XLFIX_LAB_BACKGROUND"] = "1"
                        else:
                            os.environ.pop("XLFIX_LAB_BACKGROUND", None)
                        guard()
                        for attempt in range(5):
                            try:
                                with tempfile.TemporaryDirectory(prefix="fresh-",dir=OUT) as fresh:
                                    profile = Path(fresh) if args.case == "fresh" else OUT / ("sw" if kind.endswith("-sw") else "default")
                                    row = trial(cap, kind, args.case, profile, cores if cpu == "two" else None, i)
                                    row["kind"] = label
                                    if args.case == "fresh" and kind != "slint":
                                        assert (profile/"EBWebView").is_dir(), "missing fresh runtime profile"
                                break
                            except Obstructed:
                                print("Occluded",args.case,cpu,kind,i,attempt+1,file=sys.stderr,flush=True)
                                if attempt == 4:
                                    raise
                                time.sleep(.4)
                                guard()
                        writer.writerow(row)
                        out.flush()
                        print(cpu, i, label, *(row.get(key,"-") for key in ("button_ms","full_ms","responsive_ms",
                            "confirm_to_report_ms","total_ms","private_mib")), flush=True)
    finally:
        cap.close()

if __name__ == "__main__":
    measure()
