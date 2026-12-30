"""Time optimize or repair on the original workbooks in the sample manifest on Windows."""
import argparse
import csv
import ctypes
import hashlib
import json
from pathlib import Path
import subprocess
import sys
from tempfile import TemporaryDirectory
import time
from zipfile import ZipFile

from refresh import EXE, INDEX, SAMPLE, digest, local_digest

COLUMNS = ("round sample position version input_bytes output_bytes wall_ms cpu_ms engine_ms "
           "diagnosed_ms write_ms sync_ms rules repairs fallback growth "
           "input_sha256 output_sha256 content_sha256").split()


def cpu_ms(proc):
    fields = [ctypes.c_uint64() for _ in range(4)]
    if not ctypes.windll.kernel32.GetProcessTimes(
        ctypes.c_void_p(int(proc._handle)), *map(ctypes.byref, fields)
    ):
        raise ctypes.WinError()
    return round((fields[2].value + fields[3].value) / 10000, 2)


def contents(path):
    """Read every member to EOF (including CRC checks), excluding ZIP metadata."""
    h = hashlib.sha256()
    with ZipFile(path) as z:
        for info in z.infolist():
            name = info.filename.encode()
            h.update(len(name).to_bytes(4))
            h.update(name)
            h.update(info.file_size.to_bytes(8))
            with z.open(info) as f:
                while data := f.read(1 << 20):
                    h.update(data)
    return h.hexdigest()


def measure(exe, src, out, current, policies=None, scope="optimize"):
    start = time.perf_counter_ns()
    with subprocess.Popen([exe, scope, src, out],
                          stdout=subprocess.PIPE, stderr=subprocess.PIPE) as proc:
        result, log = proc.communicate()
        wall = round((time.perf_counter_ns() - start) / 1e6, 2)
        cpu = cpu_ms(proc)
    if proc.returncode:
        raise RuntimeError(log[-1000:].decode(errors="replace"))
    events = list(map(json.loads, log.splitlines()))
    assert events[-1]["stage"] == "done"
    plan = json.loads(result)
    if policies is not None:
        if policies.setdefault(exe, plan["policy"]) != plan["policy"]:
            raise ValueError("Inconsistent policy within one benchmark")
    if current:
        assert "compression" not in plan["policy"]
    actions = plan["actions"]
    repairs = [a for a in actions if a["scope"] == "repair"]
    rules = ",".join(sorted({a["rule"] for a in actions}))
    start_write = next((e["elapsed_ms"] for e in events if e["stage"] == "write"), None)
    sealed = next((e["elapsed_ms"] for e in events if e["stage"] == "seal" and e["completed"]), None)
    write = sealed - start_write if sealed is not None else ""
    diagnosed = next(e["elapsed_ms"] for e in events if e["stage"] == "diagnosed")
    sync = [e["elapsed_ms"] for e in events if e["stage"] == "sync"]
    decisions = [sum(e["stage"] == stage and e["completed"] == 1 for e in events)
                 for stage in ("size-fallback", "repair-growth")]
    stats = [src.stat().st_size, out.stat().st_size, wall, cpu, events[-1]["elapsed_ms"],
             diagnosed, write, sync[-1] - sync[0], rules, len(repairs), *decisions]
    if current:
        assert repairs or stats[1] <= stats[0]
        assert not decisions[0] or not actions
        if not actions and not decisions[0]:
            assert not any(e["stage"] in ("write", "seal") for e in events)
    return stats, actions, repairs


def bench(args, temp, stream=None, policies=None, hashes=None, *, scope="optimize", require_identical=False):
    if require_identical and (not args.before or not __debug__):
        raise ValueError("Use --before and run without -O for strict comparisons")
    if require_identical and policies is None:
        policies = {}
    if hashes is None:
        with INDEX.open(encoding="utf-8-sig") as f:
            hashes = {SAMPLE / r["file"]: local_digest(r["sample_sha256"]) for r in csv.DictReader(f)}
    inputs = sorted(hashes, key=lambda p: int(p.stem.removeprefix("workbook")))
    for src in inputs:
        if digest(src) != hashes[src]:
            raise ValueError(f"Unexpected input fingerprint: {src}")
    if stream is None:
        stream = sys.stdout
    log = csv.writer(stream, lineterminator="\n")
    log.writerow(COLUMNS)
    seen, results, repair_sets = {}, {}, {}
    versions = [("after", args.exe)]
    if args.before:
        versions.insert(0, ("before", args.before))
    for _, exe in versions:
        subprocess.run([exe, "--help"], check=True, capture_output=True)
    if args.keep:
        args.keep.mkdir()
    for trial in range(args.rounds):
        for index, src in enumerate(inputs):
            name = src.stem
            order = versions if (index + trial) % 2 == 0 else versions[::-1]
            for position, (version, exe) in enumerate(order, 1):
                current = version == "after"
                out = temp / ("out" + src.suffix)
                stats, actions, repairs = measure(exe, src, out, current, policies, scope)
                checksum = digest(out)
                if checksum not in seen:
                    seen[checksum] = contents(out) if src.suffix == ".xlsx" else checksum
                body = seen[checksum]
                key = name, version
                assert results.setdefault(key, (checksum, actions)) == (checksum, actions), key
                assert repair_sets.setdefault(name, repairs) == repairs, key
                if current and not actions:
                    assert checksum == hashes[src], key
                previous = results.get((name, "before" if current else "after"))
                if require_identical and previous:
                    if previous != (checksum, actions) or policies[args.before] != policies[args.exe]:
                        raise ValueError(f"{name}: different policy, actions or output bytes")
                if previous and previous[1] == actions:
                    assert seen[previous[0]] == body, (key, "different content")
                log.writerow([trial + 1, name, position, version, *stats, hashes[src], checksum, body])
                stream.flush()
                if args.keep and trial == 0 and current:
                    out.rename(args.keep / (name + src.suffix))
                else:
                    out.unlink()
    assert all(digest(src) == hashes[src] for src in inputs)
    return results


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--scope", choices=["repair", "optimize"], default="optimize")
    parser.add_argument("--require-identical", action="store_true",
                        help="require equal policies, actions and output SHA-256 in every pair")
    parser.add_argument("--exe", type=Path, default=EXE)
    parser.add_argument("--before", type=Path, help="alternate with the default policy of this build")
    parser.add_argument("--keep", type=Path, help="new directory for first-round current outputs")
    parser.add_argument("--rounds", type=int, default=3)
    args = parser.parse_args()
    if args.rounds < 1:
        parser.error("rounds must be positive")
    with TemporaryDirectory(dir="target") as root:
        bench(args, Path(root), scope=args.scope, require_identical=args.require_identical)


if __name__ == "__main__":
    main()
