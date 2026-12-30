"""Audit trusted local copies from optimize and optimize --include unused-names.
Only write counts and Excel comparison rectangles, never the names or their contents.
"""
import os
import argparse
import collections
import csv
import re
import sys
import unicodedata
import xml.etree.ElementTree as ET
from pathlib import Path
from zipfile import ZipFile

sys.dont_write_bytecode = True
from check_unused_names import DEFINITION, WB, epm_options, packed_parts
from audit_remaining_names import summarize
from audit_hidden_text import LITERAL, audit
from unused_experiment import column, scan

RUNS = Path(os.environ.get("XLFIX_RUNS") or ".local/runs")

# Python's \w splits a word before a combining mark, unlike the engine.
# Keep marks, connector punctuation and join controls inside the token.
WORD = re.compile(r"[\w.\\\u200c\u200d" + "".join(
    chr(i) for i in range(sys.maxunicode + 1)
    if unicodedata.category(chr(i)) in {"Mn", "Mc", "Me", "Pc"}
) + "]+")


def check(root, i, ranges):
    name = f"workbook{i}.xlsx"
    before, after = (root / arm / name for arm in ("before", "after"))
    with ZipFile(before) as a, ZipFile(after) as b, ZipFile(Path("sample") / name) as original:
        assert a.namelist() == b.namelist()
        assert packed_parts(before, a) == packed_parts(after, b)
        xml, output = a.read(WB), b.read(WB)
        wb = ET.fromstring(xml)
        old = wb.findall(".//{*}definedName")
        kept = ET.fromstring(output).findall(".//{*}definedName")
        src = ET.fromstring(original.read(WB)).findall(".//{*}definedName")

        def key(e):
            return e.get("name").upper(), e.get("localSheetId")

        preserved = {key(e): ET.tostring(e) for e in kept}
        text = audit(Path("sample") / name, after, allow_series=True)
        assert epm_options(src) == epm_options(kept), i
        removed = [e for e in old if key(e) not in preserved]
        counts = collections.Counter(key(e)[0] for e in src)
        gone = {key(e) for e in removed}
        words = {n for n, _ in gone}
        _, eligible = summarize(src, set())
        copies = {key(e) for e in eligible}
        deduplicated = hidden_text = 0
        for e in removed:
            n, scope = key(e)
            assert len(n) > 1
            if counts[n] > 1:
                # These fixtures only have duplicate arrays. Validate every
                # scope against the original input and retain the global.
                assert scope is not None and (n, scope) in copies
                assert (n, None) in preserved
                deduplicated += 1
                continue
            assert set(e.attrib) <= {"name", "localSheetId", "hidden"}
            if LITERAL.fullmatch((e.text or "").strip()):
                assert e.get("hidden") in ("1", "true")
                hidden_text += 1
                continue
            assert e.text and not re.search(r'["\[\]{}]|#REF!', e.text)
            if e.get("hidden") in ("1", "true"):
                assert re.fullmatch(r"(?i)(?:.+!)?\$?[A-Z]{1,3}\$?[1-9]\d*(?::\$?[A-Z]{1,3}\$?[1-9]\d*)?", e.text.strip())
        assert hidden_text == text["removed_series"], i
        keys = iter(key(e) for e in old)
        expected = DEFINITION.sub(lambda m: b"" if next(keys) in gone else m[0], xml)
        assert expected == output and next(keys, None) is None
        totals = collections.Counter()
        if gone:
            bounds = {}
            assert not scan(original, words, ET.fromstring(original.read(WB)), bounds, totals, token=WORD), i
            for (sheet, _, _), (left, top, right, bottom) in sorted(bounds.items()):
                ranges.writerow([i, sheet, f"{column(left)}{top}:{column(right)}{bottom}"])
        return [i, len(old), len(kept), len(removed),
                sum(e.get("hidden") in ("1", "true") for e in removed),
                epm_options(kept), totals["formulas"], before.stat().st_size - after.stat().st_size,
                deduplicated, hidden_text]


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--root", type=Path, default=RUNS / "name-engine")
    base = parser.parse_args().root
    with (base / "counts.csv").open("w", newline="") as out, (base / "ranges.csv").open("w", newline="") as blocks:
        writer, rectangles = csv.writer(out, lineterminator="\n"), csv.writer(blocks)
        writer.writerow(["sample", "before", "after", "removed", "hidden", "epm_bytes", "formulas_checked", "saved_bytes", "deduplicated", "hidden_text"])
        rectangles.writerow(["sample", "sheet", "address"])
        for sample in range(1, 16):
            if sample not in (5, 12):
                row = check(base, sample, rectangles)
                print(row, flush=True)
                writer.writerow(row)
