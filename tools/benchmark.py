"""Measure the default release on Windows. Publishing documentation is opt-in."""
import argparse
from collections import Counter
from contextlib import contextmanager
import csv
import datetime
from io import StringIO
import json
import os
from pathlib import Path
import platform
import shutil
import subprocess
import sys
from tempfile import TemporaryDirectory

from bench_compression import bench
from check_docs import manifest, validate
from refresh import EXE, ROOT, SAMPLE, TARGET, digest, inputs, local_digest, verify_batch
from update_docs import LATEST, batch, compare, fingerprint, identity, publish


def output(*cmd):
    return subprocess.check_output(cmd, cwd=ROOT, text=True).strip()


def snapshot(log, results, names):
    files = {}
    for row in csv.DictReader(log):
        stem = row["sample"]
        name = names[stem]
        _, actions = results[stem, "after"]
        if name not in files:
            # Keep the applied rule counts, never workbook text or action descriptions.
            item = {k: row[k] for k in ("input_sha256", "output_sha256", "content_sha256")}
            item.update({k: int(row[k]) for k in ("input_bytes", "output_bytes", "fallback", "growth")})
            item["rules"] = dict(sorted(Counter(a["rule"] for a in actions).items()))
            item["actions_sha256"] = identity(actions)
            files[name] = item
        item = files[name]
        if int(row["round"]) != len(item.get("wall_ms", [])) + 1:
            raise ValueError(f"Missing or repeated trial: {name}")
        for key in ("wall_ms", "cpu_ms", "engine_ms", "diagnosed_ms"):
            item.setdefault(key, []).append(float(row[key]) if key in {"wall_ms", "cpu_ms"}
                                            else int(row[key]))
    return files


def reuse_open_times(data, previous):
    """Excel opens workbook bytes, independently of the CLI that produced them."""
    validate(previous, require_excel=True)
    if data["samples"].keys() != previous["samples"].keys():
        raise ValueError("Excel sample set changed")
    for name, item in data["samples"].items():
        old = previous["samples"][name]
        if any(item[k] != old[k] for k in ("input_sha256", "output_sha256", "actions_sha256")):
            raise ValueError(f"Excel reuse requires identical originals, copies and actions: {name}")
    for name, item in data["samples"].items():
        for key in ("sheets", "input_open_ms", "input_open_error", "output_open_ms"):
            item[key] = previous["samples"][name][key]
    data["excel"] = dict(previous["excel"], reused=True)
    validate(data, require_excel=True)


def attach_open_times(data, log):
    """Bind each Excel result to the exact workbook measured by the CLI."""
    with log.open(encoding="utf-8-sig", newline="") as stream:
        rows = list(csv.DictReader(stream))
    by_key = {(r["file"], r["kind"]): r for r in rows}
    versions = {r["excel"] for r in rows}
    expected = {(name, kind) for name in data["samples"] for kind in ("input", "output")}
    if len(by_key) != len(rows) or by_key.keys() != expected or len(versions) != 1:
        raise ValueError("Excel timings must cover each original and copy exactly once with one Excel version")
    for name, item in data["samples"].items():
        original, copy = by_key[name, "input"], by_key[name, "output"]
        if original["sha256"] != item["input_sha256"] or copy["sha256"] != item["output_sha256"]:
            raise ValueError(f"Excel workbook hash mismatch: {name}")
        if copy["error"] or (not original["error"] and original["sheets"] != copy["sheets"]):
            raise ValueError(f"Excel copy failed to open or worksheet count changed: {name}")
        item["sheets"] = int(copy["sheets"])
        item["input_open_ms"] = int(original["open_ms"]) if original["open_ms"] else None
        item["input_open_error"] = int(original["error"]) if original["error"] else None
        item["output_open_ms"] = int(copy["open_ms"])
    data["excel"] = {"version": versions.pop(), "measured_at": datetime.datetime.fromtimestamp(
        log.stat().st_mtime).astimezone().isoformat(timespec="seconds")}
    validate(data, require_excel=True)


@contextmanager
def measure_all(rounds, changed_inputs=False):
    if os.name != "nt" or not __debug__:
        raise ValueError("Use Windows Python without -O for the existing independent checks")
    source = fingerprint()
    originals = inputs()
    published = {name: local_digest(value) for name, value in manifest().items()}
    if originals != published and not changed_inputs:
        raise ValueError("sample/ differs from docs/repaired.csv. Verify originals before using --changed-inputs.")
    if not originals or (changed_inputs and not LATEST.exists()):
        raise ValueError("Changed inputs require a complete sample set and an existing baseline")
    names = {Path(name).stem: name for name in originals}
    if len(names) != len(originals):
        raise ValueError("Sample stems must be unique")
    data = {
        "schema": 1,
        "measured_at": datetime.datetime.now().astimezone().isoformat(timespec="seconds"),
        "source_sha256": source,
        "git": {"head": output("git", "rev-parse", "HEAD"),
                "dirty": bool(output("git", "status", "--porcelain"))},
        "environment": {"os": platform.system(), "rustc": output("rustc", "--version"),
                        "python": platform.python_version()},
        "command": ["xlfix", "optimize", "INPUT", "OUTPUT"],
        "profile": "release --locked",
        "rounds": rounds,
        "aggregation": "median of trials, batch totals summed per round before median",
    }
    subprocess.run(["cargo", "build", "--release", "--locked"], check=True)
    with TemporaryDirectory(dir=TARGET, prefix="benchmark-") as folder:
        temp = Path(folder)
        exe = Path(shutil.copy2(EXE, temp))
        data["executable_sha256"] = digest(exe)
        args = argparse.Namespace(exe=exe, before=None, keep=temp / "outputs", rounds=rounds)
        log, policies = StringIO(), {}
        print(f"Measuring {len(names)} workbooks x {rounds} rounds", flush=True)
        results = bench(args, temp, stream=log, policies=policies,
                        hashes={SAMPLE / name: sha for name, sha in originals.items()})
        log.seek(0)
        data["samples"] = snapshot(log, results, names)
        data["policy"] = policies[exe]
        validate(data)
        if {name: r["input_sha256"] for name, r in data["samples"].items()} != originals:
            raise ValueError("Measured sample set changed")
        verify_batch(args.keep)
        if digest(exe) != data["executable_sha256"] or fingerprint() != source:
            raise ValueError("Engine changed during benchmark. Discarding results.")
        if inputs() != originals or manifest() != published:
            raise ValueError("Inputs changed during benchmark. Discarding results.")
        yield data, args.keep


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--rounds", type=int, default=3)
    parser.add_argument("--update-docs", action="store_true", help="also time trusted files in Excel and update documentation")
    parser.add_argument("--reuse-excel", action="store_true",
                        help="retain prior Excel timings only for byte-identical inputs and outputs")
    parser.add_argument("--accept-changes", metavar="ID", help="confirm the reviewed output/action difference ID")
    parser.add_argument("--changed-inputs", action="store_true", help="measure a deliberately updated sample set")
    parser.add_argument("--fail-on-regression", action="store_true", help="block publication on performance warnings")
    args = parser.parse_args()
    if args.rounds < 3:
        parser.error("Use at least three rounds")
    os.chdir(ROOT)
    previous = json.loads(LATEST.read_text(encoding="utf-8")) if LATEST.exists() else None
    if previous is not None:
        validate(previous)
    if args.reuse_excel and (not args.update_docs or previous is None or args.changed_inputs):
        parser.error("--reuse-excel requires --update-docs and an unchanged sample set with prior measurements")
    with measure_all(args.rounds, args.changed_inputs) as (data, copies):
        finish(args, previous, data, copies)


def finish(args, previous, data, copies):
    data["previous"] = identity(previous) if previous else None
    warnings, review = compare(previous, data)
    print(f"Batch CLI {batch(data, 'wall_ms'):.2f} ms, engine {batch(data, 'engine_ms'):.2f} ms")
    for warning in warnings:
        print(f"WARNING: {warning}")
    if review:
        # Reruns vary in time. Bind approval to exact inputs, actions and outputs instead.
        delta = {name: [item[k] for k in ("input_sha256", "output_sha256", "actions_sha256")]
                 for name, item in data["samples"].items()}
        key = identity([data["previous"], data["source_sha256"], delta])[:16]
        print("\n".join(review))
        print(json.dumps(delta, indent=2))
        if args.accept_changes != key:
            sys.exit(f"Review input/output/action hashes, then rerun with --accept-changes {key}")
    if warnings and (args.fail_on_regression or not args.update_docs):
        sys.exit("Performance regression detected")
    if args.update_docs:
        if args.reuse_excel:
            reuse_open_times(data, previous)
        else:
            log = copies.parent / "open.csv"
            subprocess.run(["pwsh", "-NoProfile", "-NonInteractive", "-File", ROOT / "tools/verify.ps1",
                            "-dir", copies, "-OriginalDir", SAMPLE, "-Timings", log], check=True)
            attach_open_times(data, log)
        if fingerprint() != data["source_sha256"] or inputs() != {
                name: x["input_sha256"] for name, x in data["samples"].items()}:
            raise ValueError("Engine or samples changed during Excel verification")
        publish(data, previous)
        print(f"Updated {LATEST}, README.md and docs/samples.md")


if __name__ == "__main__":
    main()
