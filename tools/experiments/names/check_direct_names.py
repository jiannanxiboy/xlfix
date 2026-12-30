"""Compare optional copies of the trusted sample set with default optimization.
Report aggregates only. Content inspection here never selects engine edits.
"""
import argparse
import csv
from collections import Counter
from contextlib import ExitStack
import json
import sys
import xml.etree.ElementTree as ET
from pathlib import Path
from zipfile import ZipFile

sys.dont_write_bytecode = True
from audit_hidden_text import documents, literals
from check_unused_names import DEFINITION, WB, packed_parts
from unused_experiment import SAMPLES, column, scan


def text_data(path):
    hidden = docs = fragments = 0
    for rows in literals(path).values():
        hidden += sum(flag for _, flag, _ in rows)
        recovered, _ = documents([v for _, _, v in rows])
        docs += len(recovered)
        fragments += sum(len(ids) for ids, _ in recovered)
    return hidden, docs, fragments


def check(root, i, ranges):
    file = f"workbook{i}.xlsx"
    before, after = (root / side / file for side in ("before", "after"))
    with ZipFile(before) as a, ZipFile(after) as b:
        assert a.namelist() == b.namelist()
        assert packed_parts(before, a) == packed_parts(after, b)
        xml, out = a.read(WB), b.read(WB)
        old, new = ([m[0] for m in DEFINITION.finditer(data)] for data in (xml, out))
        for data, items in ((xml, old), (out, new)):
            assert len(items) == len(ET.fromstring(data).findall(".//{*}definedName"))
        remaining = Counter(new)

        def edit(m):
            if remaining[m[0]]:
                remaining[m[0]] -= 1
                return m[0]
            return b""

        assert DEFINITION.sub(edit, xml) == out
        plan = json.loads((root / f"plan{i}.json").read_text(encoding="utf8"))
        removed = sum(f["count"] for f in plan["actions"] if f["rule"] == "unused-names")
        assert removed == len(old) - len(new)
        bounds, totals = {}, Counter()
        if removed and ranges:
            scan(a, set(), ET.fromstring(xml), bounds, totals)
            for (sheet, _, _), (left, top, right, bottom) in sorted(bounds.items()):
                ranges.writerow([i, sheet, f"{column(left)}{top}:{column(right)}{bottom}"])
        prior = text_data(before)
        current = text_data(after)
        return [i, len(old), len(new), removed, before.stat().st_size - after.stat().st_size,
                *prior, *current]


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--root", type=Path, required=True)
    parser.add_argument("--ranges", action="store_true", help="Generate Excel comparison rectangles")
    args = parser.parse_args()
    with ExitStack() as stack:
        stream = stack.enter_context((args.root / "counts.csv").open("w", newline=""))
        writer = csv.writer(stream, lineterminator="\n")
        writer.writerow("sample before after removed saved_bytes hidden_before documents_before fragments_before hidden_after documents_after fragments_after".split())
        rectangles = None
        if args.ranges:
            blocks = stack.enter_context((args.root / "ranges.csv").open("w", newline=""))
            rectangles = csv.writer(blocks)
            rectangles.writerow(["sample", "sheet", "address"])
        for sample in sorted(SAMPLES):
            row = check(args.root, sample, rectangles)
            writer.writerow(row)
            print(row, flush=True)
