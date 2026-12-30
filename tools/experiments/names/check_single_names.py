"""Check the incremental single-character action on the five local sample pairs.

Run check_dead_names.py --allow-single as well for package and formula checks.
Only the local probes.csv contains identifiers. Archive the aggregates alone.
"""
import os
import argparse
import csv
import hashlib
import xml.etree.ElementTree as ET
from pathlib import Path
from zipfile import ZipFile

RUNS = Path(os.environ.get("XLFIX_RUNS") or ".local/runs")

WB = "xl/workbook.xml"


def digest(path):
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def read(path):
    with ZipFile(path) as z:
        book = ET.fromstring(z.read(WB))
    items = {}
    for elem in book.iterfind(".//{*}definedName"):
        key = (elem.attrib["name"].upper(), elem.get("localSheetId"))
        assert key not in items
        items[key] = elem.text, elem.get("hidden") in ("1", "true")
    return items, len(book.findall(".//{*}sheet"))


def compare(root, sample, probes, manifest):
    name = f"workbook{sample}.xlsx"
    before, after = (root / group / name for group in ("before", "after"))
    previous = digest(before)
    assert previous == manifest[name]["output_sha256"]
    a, sheets = read(before)
    b, remaining_sheets = read(after)
    assert remaining_sheets == sheets and b.items() <= a.items()
    gone = a.keys() - b.keys()
    other = {n for (n, s), (v, hidden) in a.items() if v != "#REF!"}
    singles = {(n, s) for (n, s), (v, hidden) in a.items() if v == "#REF!" and len(n) == 1}
    # In these samples every surviving single-character error has a conflict.
    assert gone == {(n, s) for n, s in singles if n not in other}
    for n, scope in a:
        if (n, scope) not in singles:
            continue
        assert n.isalpha() or n in ("_", "\\")
        # Use a sheet where a global is not shadowed, or the actual local sheet.
        if scope is None:
            index = next((j for j in range(sheets) if (n, str(j)) not in a), None)
            assert index is not None, "No unshadowed sheet for the probe"
        else:
            index = int(scope)
        assert 0 <= index < sheets
        probes.writerow([sample, index + 1, n, "removed" if (n, scope) in gone else "kept",
                         "global" if scope is None else "local"])
    return {
        "sample": sample, "before": len(a), "after": len(b),
        "ref_before": sum(v == "#REF!" for v, _ in a.values()),
        "ref_after": sum(v == "#REF!" for v, _ in b.values()),
        "removed": len(gone), "single_kept": len(singles - gone),
        "global_removed": sum(s is None for n, s in gone),
        "local_removed": sum(s is not None for n, s in gone),
        "visible_removed": sum(not a[k][1] for k in gone),
        "hidden_removed": sum(a[k][1] for k in gone),
        "bytes_saved": before.stat().st_size - after.stat().st_size,
        "before_sha256": previous, "after_sha256": digest(after),
    }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--root", type=Path, default=RUNS / "single-char")
    root = parser.parse_args().root
    with (root / "before.csv").open(encoding="utf-8-sig") as f:
        manifest = {row["file"]: row for row in csv.DictReader(f)}
    with (root / "probes.csv").open("w", encoding="utf-8-sig", newline="") as f:
        probes = csv.writer(f)
        probes.writerow(["sample", "sheet", "token", "action", "scope"])
        results = [compare(root, i, probes, manifest) for i in (7, 8, 10, 11, 14)]
    with (root / "counts.csv").open("w", encoding="utf-8", newline="") as f:
        writer = csv.DictWriter(f, fieldnames=results[0].keys(), lineterminator="\n")
        writer.writeheader()
        writer.writerows(results)


if __name__ == "__main__":
    main()
