"""Compare two actual release binaries without loading, registering or modifying Excel.
PW_RENDERFULLCONTENT tests paintable content, NOT DWM presentation or monitor latency.
The optional flow addresses only windows in the process started by this script.
"""
import argparse
import csv
import hashlib
import math
from pathlib import Path
from statistics import median
from tempfile import TemporaryDirectory
import time

import numpy as np
import psutil
from bench import (BOOK, HEIGHT, LAB, WIDTH, Capture, c, child_processes, classname, g, launch,
                   now, owned, pid_of, post, shutdown, title, u, w, wait)

u.PrintWindow.argtypes = [w.HWND, w.HDC, w.UINT]
u.SendMessageW.argtypes = [w.HWND, w.UINT, w.WPARAM, w.LPCWSTR]
u.SendMessageTimeoutW.argtypes = [w.HWND, w.UINT, w.WPARAM, w.LPARAM, w.UINT, w.UINT,
                                   c.POINTER(c.c_size_t)]
u.FindWindowExW.restype = w.HWND
u.FindWindowExW.argtypes = [w.HWND, w.HWND, w.LPCWSTR, w.LPCWSTR]


def painted(cap, hwnd, legacy):
    if not u.PrintWindow(hwnd, cap.dc, 3):
        return False
    g.GdiFlush()
    x, y = (495, 448) if legacy else (419, 336)
    patch = cap.px[y-14:y+14, x-49:x+49, :3]
    label = cap.px[320:360, 380:610, 1] if legacy else cap.px[94:127, 371:613, 1]
    button = (patch[:, :, 1] > 70) & (patch[:, :, 2] < 125) & (patch[:, :, 1] > patch[:, :, 2])
    return np.count_nonzero(button) > 1600 and np.ptp(patch[:, :, 1]) > 80 and np.ptp(label) > 90


def flow(proc, h, legacy, row, delay):
    if legacy:
        assert classname(h) == "Window Class" and pid_of(h) == proc.pid
        for msg, flags in ((0x200, 0), (0x201, 1), (0x202, 0)):
            post(h, msg, flags, 495 | (448 << 16))
    else:
        pane = u.FindWindowExW(h, 0, "XlfixPicker", None)
        button = u.GetDlgItem(pane, 1)
        assert button and pid_of(button) == proc.pid and classname(button) == "Button"
        post(button, 245)  # BM_CLICK, no global mouse or keyboard input
    clicked = now()
    dlg = wait(proc, lambda: owned(proc, True))

    def responsive():
        field, ack = u.GetDlgItem(dlg, 1148), c.c_size_t()
        if field and u.GetDlgItem(dlg, 1) and u.SendMessageTimeoutW(dlg, 0, 0, 0, 2, 15, c.byref(ack)):
            return field
        return None

    field = wait(proc, responsive)
    row["open_ms"] = round((now()-clicked)*1000, 2)
    time.sleep(delay)
    assert dlg == owned(proc, True) and classname(field) == "ComboBoxEx32"
    assert u.SendMessageW(field, 12, 0, str(BOOK))
    confirmed = now()
    post(dlg, 273, 1)
    wait(proc, lambda: title(h).endswith("诊断完成"), 20)
    row["review_ms"] = round((now()-confirmed)*1000, 2)


def observe(exe, legacy, cpus, profile, cap, delay):
    proc, start = launch("release", profile, limited=cpus, executable=exe)
    try:
        h = wait(proc, lambda: owned(proc))
        region = w.RECT()
        u.GetClientRect(h, c.byref(region))
        assert (region.right, region.bottom) == (WIDTH, HEIGHT) and u.GetDpiForWindow(h) == 96
        def responds():
            pane = u.FindWindowExW(h, 0, "XlfixPicker", None) if not legacy else None
            control = h if legacy else u.GetDlgItem(pane, 1) if pane else None
            ack = c.c_size_t()
            return (control and u.IsWindowVisible(control) and u.IsWindowEnabled(control) and
                    u.SendMessageTimeoutW(control, 0, 0, 0, 2, 15, c.byref(ack)))
        wait(proc, responds)
        row = {"respond_ms": round((now()-start)*1000, 2)}
        if delay is None:
            # PrintWindow may block the caller even after the target has started
            # processing messages. Measure separate, untouched flow launches.
            wait(proc, lambda: painted(cap, h, legacy))
            row["paint_ms"] = round((now()-start)*1000, 2)
            time.sleep(.18)
        else:
            flow(proc, h, legacy, row, delay)
            # Let the renderer settle. This delay is outside all latency metrics.
            time.sleep(.6)
        samples = []
        for child in child_processes(proc):
            try:
                if cpus:
                    assert set(child.cpu_affinity()) <= set(cpus), "Child escaped CPU limit"
                samples.append(child.memory_info().private)
            except psutil.NoSuchProcess:
                continue
        if delay is None or legacy:
            assert len(samples) == 1, "Unexpected child process before opening a page"
        else:
            assert len(samples) > 1 and profile.is_dir(), "WebView2 did not use the isolated profile"
        row.update(private_mib=round(sum(samples) / 2**20, 2), processes=len(samples))
        return row
    finally:
        shutdown(proc)


def digest(file):
    return hashlib.sha256(file.read_bytes()).hexdigest()


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("output", type=Path)
    ap.add_argument("--old", type=Path, required=True, help="0.2.1 Slint release executable")
    ap.add_argument("--client", type=Path, default=LAB.parent / "excel/target/release/xlfix_desktop.exe")
    ap.add_argument("--cpus", nargs="+", type=int)
    ap.add_argument("--rounds", type=int, default=20)
    ap.add_argument("--flow-rounds", type=int, default=0, help="Requires the local verified workbook1.xlsx")
    ap.add_argument("--fresh-profile", action="store_true", help="Create a new WebView2 data directory per launch")
    ap.add_argument("--delay", type=float, default=1.5, help="Seconds to spend in the file picker")
    args = ap.parse_args()
    assert min(args.rounds, args.flow_rounds, args.delay) >= 0 and args.rounds + args.flow_rounds > 0
    assert WIDTH == 990 and HEIGHT == 700 and set(args.cpus or []) <= set(psutil.Process().cpu_affinity())
    if args.flow_rounds:
        with (LAB.parents[1] / "docs/repaired.csv").open(encoding="utf-8-sig") as f:
            expected = next(r for r in csv.DictReader(f) if r["file"] == BOOK.name)["sample_sha256"].lower()
        assert digest(BOOK) == expected
    clients = {"legacy": args.old.resolve(), "vue": args.client.resolve()}
    hashes = {k: digest(path) for k, path in clients.items()}
    assert len(set(hashes.values())) == 2
    cpus = ["all", "limited"] if args.cpus else ["all"]
    cap = Capture()
    rows = []
    try:
        with TemporaryDirectory() as tmp, args.output.open("x", newline="", encoding="utf-8") as stream:
            writer = csv.DictWriter(stream, fieldnames="client sha256 cpus case round delay_s profile respond_ms paint_ms private_mib processes open_ms review_ms".split())
            writer.writeheader()
            for stage, rounds in (("home", args.rounds), ("flow", args.flow_rounds)):
                if not rounds:
                    continue
                delay = args.delay if stage == "flow" else None
                for i in range(-1, rounds):
                    for mode in cpus[::1 if i % 2 else -1]:
                        for name in list(clients)[::1 if i % 2 else -1]:
                            limited = args.cpus if mode == "limited" else None
                            profile = f"{mode}-{stage}-{i}" if args.fresh_profile else mode
                            data = observe(clients[name], name == "legacy", limited, Path(tmp) / profile, cap, delay)
                            row = dict(client=name, sha256=hashes[name], cpus=str(limited or "all"),
                                       case=stage, round=i, delay_s=delay,
                                       profile="fresh" if args.fresh_profile else "reuse", **data)
                            writer.writerow(row)
                            stream.flush()
                            if i >= 0:
                                rows.append(row)
    finally:
        cap.close()
    if args.flow_rounds:
        assert digest(BOOK) == expected
    for key in sorted({(r["client"], r["cpus"], r["case"]) for r in rows}):
        group = [r for r in rows if (r["client"], r["cpus"], r["case"]) == key]
        metrics = {}
        for field in ("respond_ms", "paint_ms", "private_mib") if key[2] == "home" else ("open_ms", "review_ms", "private_mib"):
            values = sorted(r[field] for r in group)
            metrics[field] = round(median(values), 1)
            if len(values) >= 20:
                metrics[field+"_p95"] = values[math.ceil(.95*len(values))-1]
        print(key, len(group), metrics)


if __name__ == "__main__":
    main()
