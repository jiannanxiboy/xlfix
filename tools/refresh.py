"""Build and check the optimize sample set before publishing it as one batch."""
import argparse
import csv
import hashlib
import json
import os
from pathlib import Path
import subprocess
import sys
from tempfile import TemporaryDirectory

ROOT = Path(__file__).resolve().parents[1]
SAMPLE = ROOT / "sample"
OUT = ROOT / "repaired"
INDEX = ROOT / "docs/repaired.csv"
TARGET = ROOT / "target"
EXE = TARGET / "release" / ("xlfix.exe" if os.name == "nt" else "xlfix")


def local_digest(value):
    """Resolve an anonymous ID only when checking a private local data set."""
    path = ROOT / ".local" / "xlfix-private" / "benchmark-ids.json"
    if path.is_file():
        return json.loads(path.read_text(encoding="utf-8")).get(value, value)
    return value


def digest(path):
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def inputs():
    return {p.name: digest(p) for p in sorted(SAMPLE.iterdir())
            if p.is_file() and not p.name.startswith("~$")
            and p.suffix.lower() in {".xls", ".xlsx"}}


def check_previous():
    if OUT.is_symlink() or OUT.resolve() != OUT:
        raise RuntimeError("repaired must be a local directory")
    if not OUT.exists() or not any(OUT.iterdir()):
        return
    with INDEX.open(encoding="utf-8") as f:
        expected = {row["file"]: row.get("output_sha256") or row["runtime_sha256"]
                    for row in csv.DictReader(f)}
    for path in OUT.iterdir():
        if (path.is_symlink() or not path.is_file() or path.name not in expected
                or digest(path) != local_digest(expected[path.name])):
            raise RuntimeError(f"Move modified or unrelated files out of repaired first: {path}")


def verify_batch(batch):
    for check in ["check.py", "check_links.py"]:
        subprocess.run([sys.executable, ROOT / "tools" / check, batch], cwd=ROOT, check=True)


def check_published():
    """Check the installed batch against the benchmark without rebuilding or replacing it."""
    from check_docs import check as check_docs

    measured = check_docs(strict=True, samples=True)["samples"]
    with INDEX.open(encoding="utf-8-sig") as stream:
        rows = list(csv.DictReader(stream))
    if len(rows) != len(measured) or {r["file"] for r in rows} != measured.keys():
        raise RuntimeError("Published file list differs from latest.json")
    for row in rows:
        name = row["file"]
        item = measured[name]
        compression = ("excel" if name.endswith(".xlsx") else "biff") if item["rules"] else "copy"
        if (row["scope"] != "optimize" or row["compression"] != compression
                or row["sample_sha256"] != item["input_sha256"]
                or int(row["sample_bytes"]) != item["input_bytes"]
                or row["output_sha256"] != item["output_sha256"]
                or int(row["output_bytes"]) != item["output_bytes"]
                or row["actions"].split() != sorted(item["rules"])):
            raise RuntimeError(f"Published manifest differs from latest.json: {name}")
    check_previous()
    for name in measured:
        if not (OUT / name).is_file():
            raise RuntimeError(f"Missing published workbook: {name}")
    print(f"Verified {len(rows)} published workbooks against the manifest and latest.json")


def refresh(include_blanks=False):
    from check_docs import check as check_docs

    flags = ["--include", "blank-styles"] if include_blanks else []
    os.chdir(ROOT)
    check_previous()
    previous = {}
    if INDEX.exists():
        with INDEX.open(encoding="utf-8") as f:
            previous = {row["file"]: row for row in csv.DictReader(f)}
    original = inputs()
    if not original:
        raise RuntimeError("No Excel samples found")
    subprocess.run(["cargo", "build", "--release", "--locked"], check=True)
    with TemporaryDirectory(dir=TARGET, prefix="refresh-") as folder:
        temp = Path(folder)
        batch = temp / "new"
        batch.mkdir()
        index = temp / "index.csv"
        with index.open("w", encoding="utf-8", newline="") as stream:
            writer = csv.writer(stream, lineterminator="\n")
            writer.writerow(["file", "sample_sha256", "output_sha256", "scope", "include", "compression",
                             "sample_bytes", "output_bytes", "saved_bytes", "saved_pct", "actions"])
            for i, (name, sha) in enumerate(original.items(), 1):
                print(f"[{i}/{len(original)}] {name}", flush=True)
                dest = batch / name
                with (temp / "events.log").open("w+b") as events:
                    result = subprocess.run([EXE, "optimize", SAMPLE / name, dest, *flags],
                                            stdout=subprocess.PIPE, stderr=events)
                    if result.returncode:
                        events.seek(max(0, events.tell() - 1500))
                        raise RuntimeError(events.read().decode(errors="replace"))
                plan = json.loads(result.stdout)
                actions = plan["actions"]
                compression = ("excel" if name.lower().endswith(".xlsx") else "biff") if actions else "copy"
                rules = sorted({a["rule"] for a in actions})
                before, after = (SAMPLE / name).stat().st_size, dest.stat().st_size
                saved = before - after
                old = previous.get(name, {})
                delta = ""
                if (old.get("sample_sha256") == sha and old.get("output_bytes")
                        and old.get("scope") == plan["policy"]["scope"]
                        and old.get("include") == ("blank-styles" if include_blanks else "")
                        and old.get("compression") == compression):
                    delta = f", vs previous {after - int(old['output_bytes']):+d} B"
                print(f"  {before} -> {after} B, saved {100 * saved / before:.2f}%{delta}")
                writer.writerow([name, sha, digest(dest), plan["policy"]["scope"],
                                 "blank-styles" if include_blanks else "", compression,
                                 before, after, saved,
                                 f"{100 * saved / before:.4f}", " ".join(rules)])
        verify_batch(batch)
        check_docs(strict=True, samples=True, staged=index)
        if inputs() != original:
            raise RuntimeError("Samples changed during refresh")
        check_previous()
        # Keep the previous set outside the temporary directory until both
        # the new workbooks and their manifest have been published.
        backup = TARGET / "repaired-previous"
        if backup.exists() or backup.is_symlink():
            raise RuntimeError(f"Previous backup needs inspection: {backup}")
        if OUT.exists():
            OUT.rename(backup)
        try:
            batch.rename(OUT)
            try:
                index.replace(INDEX)
            except BaseException:
                OUT.rename(batch)
                raise
        except BaseException:
            if backup.exists():
                backup.rename(OUT)
            raise
        if backup.exists():
            backup.rename(temp / "old")
        print(f"Published {len(original)} workbooks to {OUT}")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--check", action="store_true", help="verify published hashes and completeness without writing")
    mode.add_argument("--include", choices=["blank-styles"], help="explicitly request blank-styles (already enabled by default)")
    args = parser.parse_args()
    if args.check:
        check_published()
    else:
        refresh(include_blanks=args.include == "blank-styles")
