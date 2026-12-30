"""Run from the repo root with 64-bit Python on Windows. All fixtures are disposable."""
import argparse
import ctypes as c
from ctypes import wintypes as w
import json
from pathlib import Path
import shutil
import subprocess
import tempfile
import time
from zipfile import ZipFile, ZIP_STORED, ZIP_DEFLATED

MIB = 1 << 20
LIMIT = 128 * MIB
EXE = Path("target/release/xlfix.exe")
kernel = c.WinDLL("kernel32", use_last_error=True)
kernel.CreateJobObjectW.restype = w.HANDLE


class BasicLimits(c.Structure):
    _fields_ = [
        ("times", c.c_int64 * 2), ("flags", w.DWORD),
        ("working_set", c.c_size_t * 2), ("active", w.DWORD),
        ("affinity", c.c_size_t), ("priority", w.DWORD), ("schedule", w.DWORD),
    ]


class ExtendedLimits(c.Structure):
    _fields_ = [
        ("basic", BasicLimits), ("io", c.c_uint64 * 6),
        ("process_memory", c.c_size_t), ("job_memory", c.c_size_t),
        ("peak_process", c.c_size_t), ("peak_job", c.c_size_t),
    ]


def check(ok):
    if not ok:
        raise c.WinError(c.get_last_error())


def limited(command):
    # Only the Rust process is assigned to this private job. Python and Excel are unaffected.
    job = w.HANDLE(kernel.CreateJobObjectW(None, None))
    check(job.value)
    limits = ExtendedLimits()
    limits.basic.flags = 0x100  # JOB_OBJECT_LIMIT_PROCESS_MEMORY
    limits.process_memory = LIMIT
    try:
        check(kernel.SetInformationJobObject(job, 9, c.byref(limits), c.sizeof(limits)))
        start = time.perf_counter()
        with subprocess.Popen(command, stdout=subprocess.PIPE,
                              stderr=subprocess.PIPE) as proc:
            try:
                check(kernel.AssignProcessToJobObject(job, w.HANDLE(int(proc._handle))))
            except Exception:
                proc.kill()
                raise
            plan, log = proc.communicate()
        elapsed = time.perf_counter() - start
        if proc.returncode:
            raise RuntimeError((plan[-500:] + log[-500:]).decode(errors="replace"))
        check(kernel.QueryInformationJobObject(job, 9, c.byref(limits), c.sizeof(limits), None))
        return plan, log, elapsed, limits.peak_process
    finally:
        kernel.CloseHandle(job)


def run(src, scope, out, goals=None):
    flags = ["--goals", goals] if goals else []
    plan, log, elapsed, peak = limited([EXE, scope, src, out, *flags])
    events = [json.loads(line) for line in log.splitlines()]
    assert events[-1]["stage"] == "done"
    assert all(0 <= e["completed"] <= e["total"] for e in events)
    before, after = max(zip(events, events[1:]),
                        key=lambda pair: pair[1]["elapsed_ms"] - pair[0]["elapsed_ms"])
    gap = after["elapsed_ms"] - before["elapsed_ms"]
    sync = [e for e in events if e["stage"] == "sync"]
    assert len(sync) >= 2 and sync[0]["completed"] == 0 and sync[-1]["completed"] == 1
    assert all(e["total"] == 1 and e["unit"] == "files" for e in sync)
    assert all(e["completed"] == 0 and e["object"] == sync[0]["object"] for e in sync[:-1])
    waits = [e["wait_ms"] for e in sync[1:-1]]
    assert all(a < b for a, b in zip([0] + waits, waits))
    assert events.index(sync[-1]) < next(i for i, e in enumerate(events) if e["stage"] == "publish")
    sync_ms = sync[-1]["elapsed_ms"] - sync[0]["elapsed_ms"]
    sync_gap = max(b["elapsed_ms"] - a["elapsed_ms"] for a, b in zip(sync, sync[1:]))
    print(f"{src.name} {scope} goals={goals or 'all'} seconds={elapsed:.3f} limit_MiB={LIMIT // MIB} "
          f"peak_commit_MiB={peak / MIB:.2f} max_gap_ms={gap} "
          f"gap_stages={before['stage']}->{after['stage']} sync_ms={sync_ms} "
          f"wait_events={len(waits)} sync_gap_ms={sync_gap}", flush=True)
    return json.loads(plan)["actions"], events


def dense(root):
    # The ordinary CLI intentionally skips the dense sheets when no rule
    # needs them. Exercise both that path and the scanner directly.
    for sample in (13, 14, 15):
        src = Path(f"sample/workbook{sample}.xlsx")
        actions, events = run(src, "optimize", root / src.name)
        assert {a["rule"] for a in actions} == {
            13: set(), 14: {"blank-styles", "compact-links"}, 15: {"blank-styles", "compact-links"}
        }[sample]
        assert any(e["stage"] == "scan" for e in events) == (sample in (14, 15))
    build = subprocess.check_output([
        "cargo", "test", "-p", "xlfix-core", "--release", "--locked", "--offline", "--lib",
        "--no-run", "--message-format=json",
    ])
    [exe] = [row["executable"] for row in map(json.loads, build.splitlines())
             if row.get("executable") and row["profile"]["test"]]
    for name in ("dense_values", "dense_styles", "dense_over_4gib"):
        test = "xml::sheets::dense::" + name
        out, _, _, peak = limited([exe, "--ignored", "--exact", test, "--nocapture"])
        assert b"1 passed" in out and b"identical=true" in out
        print(f"{name} limit_MiB={LIMIT // MIB} peak_commit_MiB={peak / MIB:.2f}", flush=True)
        for line in out.decode().splitlines():
            if "sample=" in line:
                print(line[line.index("sample="):], flush=True)


def case(root, sample, padding, scope, stored=False):
    src = Path(f"sample/workbook{sample}.xlsx")
    big = root / f"expanded{sample}.xlsx"
    blank = b" " * MIB
    with ZipFile(src) as original, ZipFile(big, "x", ZIP_STORED if stored else ZIP_DEFLATED,
                                          compresslevel=None if stored else 1) as dst:
        for name in original.namelist():
            if name not in padding:
                with original.open(name) as r, dst.open(name, "w") as f:
                    shutil.copyfileobj(r, f, MIB)
                continue
            head, tail = original.read(name).split(b"?>", 1)
            with dst.open(name, "w", force_zip64=stored) as f:
                f.write(head + b"?>")
                for _ in range(padding[name]):
                    f.write(blank)
                f.write(tail)
    for goals in (["recovery", None] if stored else [None]):
        variant = f"{scope}-{goals or 'all'}"
        reference = root / f"reference-{sample}-{variant}.xlsx"
        out = root / f"out-{sample}-{variant}.xlsx"
        actions, _ = run(src, scope, reference, goals)
        actual, events = run(big, scope, out, goals)
        assert actual == actions
        if stored:
            assert big.stat().st_size > 2**32
            stage = "copy" if goals == "recovery" else "rewrite"
            assert any(e["stage"] == stage and e["completed"] == e["total"] > 2**32 for e in events)
        elif sample == 3:
            assert any(e["stage"] == "open-xml" and e["completed"] == e["total"] > LIMIT
                       for e in events)
        else:
            assert {"workbook-read", "workbook-refs", "link-read"} <= {e["stage"] for e in events}
        with ZipFile(reference) as expected, ZipFile(out) as result:
            assert result.namelist() == expected.namelist()
            for name in result.namelist():
                if name not in padding:
                    assert result.read(name) == expected.read(name)
                    continue
                head, tail = expected.read(name).split(b"?>", 1)
                info = result.getinfo(name)
                assert info.file_size == expected.getinfo(name).file_size + padding[name] * MIB
                if stored:
                    assert info.extract_version >= 45
                    # An untouched sheet can now shrink below the ZIP64 offset threshold.
                    assert info.file_size > 2**32
                    assert info.compress_type == ZIP_DEFLATED
                with result.open(name) as f:
                    assert f.read(len(head) + 2) == head + b"?>"
                    for _ in range(padding[name]):
                        assert f.read(MIB) == blank
                    assert f.read() == tail
                print(f"OK {variant} {name} size={info.file_size} compressed={info.compress_size}")
        out.unlink()


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("--zip64", action="store_true", help="also exercise a stored 4 GiB member")
    parser.add_argument("--dense", action="store_true", help="also scan real large sheets under the job limit")
    args = parser.parse_args()
    if args.zip64 and shutil.disk_usage("target").free < 10 << 30:
        raise RuntimeError("ZIP64 test needs 10 GiB of free space")
    with tempfile.TemporaryDirectory(dir="target") as folder:
        if args.dense:
            dense(Path(folder))
        case(Path(folder), 11, {"xl/workbook.xml": 24, "xl/externalLinks/externalLink3.xml": 24},
             "optimize")
        with tempfile.TemporaryDirectory(dir=folder) as sheets:
            case(Path(sheets), 3, {"xl/worksheets/sheet1.xml": 129}, "repair")
        if args.zip64:
            case(Path(folder), 3, {"xl/styles.xml": 4096}, "repair", stored=True)
