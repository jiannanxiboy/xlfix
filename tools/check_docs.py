"""Check generated benchmark sections without building or running xlfix."""
import argparse
import csv
import json
import math
import os
import re
import sys

from refresh import INDEX, SAMPLE, inputs, local_digest
from update_docs import LATEST, baseline, compare, fingerprint, render, replace_block

REMEASURE = "py -B tools/benchmark.py --update-docs"


def manifest():
    with INDEX.open(encoding="utf-8-sig") as f:
        rows = list(csv.DictReader(f))
    result = {r["file"]: r["sample_sha256"] for r in rows}
    if not rows or len(result) != len(rows) or any(
        not re.fullmatch(r"workbook[1-9]\d*\.xlsx?", name) for name in result
    ):
        raise ValueError(f"Invalid sample manifest: {INDEX}")
    return result


def validate(data, require_excel=False):
    def positive(value):
        return type(value) is int and value > 0

    if data["schema"] != 1 or not data["samples"] or data["rounds"] < 3:
        raise ValueError("Incomplete benchmark snapshot")
    if require_excel and not data.get("excel", {}).get("version"):
        raise ValueError("Missing Excel timings. Run " + REMEASURE)
    for name, item in data["samples"].items():
        if not re.fullmatch(r"workbook[1-9]\d*\.xlsx?", name):
            raise ValueError(f"Invalid sample name: {name}")
        for key in ("wall_ms", "engine_ms", "diagnosed_ms", "cpu_ms"):
            if len(item[key]) != data["rounds"] or not all(math.isfinite(t) and t >= 0 for t in item[key]):
                raise ValueError(f"Invalid {key} trials for {name}")
        for key in ("input_sha256", "output_sha256", "content_sha256", "actions_sha256"):
            if not re.fullmatch(r"[0-9a-f]{64}", item[key]):
                raise ValueError(f"Invalid {key} for {name}")
        if item["input_bytes"] <= 0 or item["output_bytes"] <= 0:
            raise ValueError(f"Invalid file size for {name}")
        if require_excel:
            opened, failure = item["input_open_ms"], item["input_open_error"]
            rejected = (opened is None and failure == -2146827284
                        and item["input_sha256"] != item["output_sha256"])
            if (not positive(item["sheets"]) or not positive(item["output_open_ms"])
                    or not (rejected or (positive(opened) and failure is None))):
                raise ValueError(f"Invalid worksheet count or Excel timings for {name}")


def check_inputs(data, strict=False, samples=False, staged=None):
    validate(data, require_excel=True)
    stale = []
    if data["source_sha256"] != fingerprint():
        stale.append("engine source or default rules")
    expected = {name: row["input_sha256"] for name, row in data["samples"].items()}
    if staged is None and manifest() != expected:
        stale.append("sample manifest")
    if staged is not None:
        with staged.open(encoding="utf-8-sig") as stream:
            rows = list(csv.DictReader(stream))
        upcoming = {r["file"]: (r["sample_sha256"], r["output_sha256"]) for r in rows}
        measured = {name: (x["input_sha256"], x["output_sha256"]) for name, x in data["samples"].items()}
        if len(rows) != len(upcoming) or upcoming != measured:
            raise ValueError(f"Staged inputs or outputs differ from latest.json. Run {REMEASURE}")
    actual = inputs() if SAMPLE.is_dir() else {}
    if samples or actual:
        stale += [name for name in sorted(actual.keys() | expected.keys())
                  if actual.get(name) != local_digest(expected.get(name))]
    if stale:
        msg = f"Stale benchmark ({', '.join(stale)}). Run {REMEASURE}"
        if strict or (samples and actual != expected):
            raise ValueError(msg)
        print(f"WARNING: {msg}", file=sys.stderr)
    return not stale


def check(strict=False, samples=False, staged=None):
    data = json.loads(LATEST.read_text(encoding="utf-8"))
    current = check_inputs(data, strict, samples, staged)
    warnings, _ = compare(baseline(data), data)
    for path, block in render(data).items():
        text = path.read_text(encoding="utf-8")
        if replace_block(text, block) != text:
            raise ValueError(f"Benchmark differs from latest.json: {path}. Run py -B tools/update_docs.py")
    prefix = "::warning file=docs/samples.md::" if os.getenv("GITHUB_ACTIONS") == "true" else "WARNING: "
    for warning in warnings:
        print(prefix + warning, file=sys.stderr)
    if current:
        print(f"Benchmark docs OK: {len(data['samples'])} samples, source {data['source_sha256'][:12]}")
    return data


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--strict", action="store_true", help="fail on stale source or inputs")
    parser.add_argument("--samples", action="store_true", help="require all private sample hashes")
    args = parser.parse_args()
    try:
        check(args.strict or os.getenv("CI", "").lower() in {"true", "1"}, args.samples)
    except (OSError, ValueError, KeyError, TypeError) as error:
        sys.exit(f"Benchmark check failed: {error}")
