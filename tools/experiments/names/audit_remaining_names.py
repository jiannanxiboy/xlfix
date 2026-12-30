"""Measure residual defined names in trusted sample copies, without changing engine policy.

Input is optimize --include unused-names. Optional experiment keeps the matching
global constant and omits only redundant locals in fresh, isolated workbooks.
"""
import argparse
import csv
import re
import shutil
import subprocess
import sys
import xml.etree.ElementTree as ET
from collections import Counter, defaultdict
from pathlib import Path
from zipfile import ZipFile

sys.dont_write_bytecode = True
from check_unused_names import DEFINITION, WB, epm_options, packed_parts
from unused_experiment import SAMPLES, column, hidden, scan

ITEM = re.compile(r'"(?:[^"]|"")*"|TRUE|FALSE|#(?:N/A|VALUE!|NAME\?|DIV/0!|NULL!|NUM!|REF!)'
                  r'|[-+]?(?:\d+\.?\d*|\.\d+)(?:[Ee][+-]?\d+)?')
FIELDS = ("total hidden short_text unique_hidden_short_unmentioned arrays same_arrays "
          "array_locals_unmentioned probe_locals probe_hidden ref_error external other "
          "mentioned repeated different_values").split()


def kind(value):
    # Descriptive bins only. The spelling of the defined name is irrelevant.
    if re.fullmatch(r'"[A-Za-z][0-9]+"', value):
        return "short_text"
    if re.fullmatch(r'"(?:[^"]|"")*"', value):
        return "other"
    if value == "#REF!":
        return "ref_error"
    if re.fullmatch(r'\{.*\}', value, re.S):
        shape = ITEM.sub("x", value)
        if re.fullmatch(r'\{x(?:[,;]x)*\}', shape) and len(set(map(len, shape[1:-1].split(";")))) == 1:
            return "arrays"
    return "external" if re.search(r'\[\d+\]', value) else "other"


def summarize(items, hits):
    groups = defaultdict(list)
    for e in items:
        groups[e.get("name").upper()].append(e)
    counts, drop = Counter(total=len(items)), set()
    for key, group in groups.items():
        n = len(group)
        same = len({e.text for e in group}) == 1
        scopes = {e.get("localSheetId") for e in group}
        if n > 1:
            counts["repeated"] += n
            if not same:
                counts["different_values"] += n
        if key in hits:
            counts["mentioned"] += n
        cohort = (n > 1 and same and None in scopes and key not in hits
                  and len(scopes) == n and len({e.get("name") for e in group}) == 1
                  and len({hidden(e) for e in group}) == 1
                  and all(set(e.attrib) <= {"name", "hidden", "localSheetId"} for e in group)
                  and re.fullmatch(r'(?:[^\W\d]|\\)[\w.\\]+', group[0].get("name")))
        for e in group:
            category = kind(e.text or "")
            counts[category] += 1
            counts["hidden"] += hidden(e)
            if category == "short_text" and n == 1 and hidden(e) and key not in hits:
                counts["unique_hidden_short_unmentioned"] += 1
            if category == "arrays" and n > 1 and same:
                counts["same_arrays"] += 1
                if None in scopes and e.get("localSheetId") is not None and key not in hits:
                    counts["array_locals_unmentioned"] += 1
                    if cohort:
                        counts["probe_locals"] += 1
                        counts["probe_hidden"] += hidden(e)
                        drop.add(e)
    assert counts["total"] == sum(counts[k] for k in ("short_text", "arrays", "ref_error", "external", "other"))
    return counts, drop


def probe(root, exe, source, archive, xml, items, drop):
    seq = iter(items)
    data = DEFINITION.sub(lambda m: b"" if next(seq) in drop else m[0], xml)
    assert next(seq, None) is None
    kept = ET.fromstring(data).findall(".//{*}definedName")
    assert [ET.tostring(e) for e in kept] == [ET.tostring(e) for e in items if e not in drop]
    assert epm_options(items) == epm_options(kept)
    raw = root / "raw" / (source.stem + ".xml")
    output = root / "after" / source.name
    raw.write_bytes(data)
    subprocess.run([exe, source, raw, output], check=True)
    with ZipFile(output) as z:
        assert z.read(WB) == data and packed_parts(source, archive) == packed_parts(output, z)
    return source.stat().st_size - output.stat().st_size


def main():
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument("--input", type=Path, required=True)
    cli.add_argument("--root", type=Path, required=True, help="Fresh output directory")
    cli.add_argument("--zip-helper", type=Path, help="Optional experimental unused_zip executable")
    args = cli.parse_args()
    args.root.mkdir(parents=True)
    if args.zip_helper:
        for folder in ("before", "after", "raw"):
            (args.root / folder).mkdir()
    with (args.root / "counts.csv").open("w", newline="") as out, (args.root / "ranges.csv").open("w", newline="") as blocks:
        writer = csv.writer(out, lineterminator="\n")
        writer.writerow(["sample", *FIELDS, "probe_saved_bytes"])
        ranges = csv.writer(blocks)
        ranges.writerow(["sample", "sheet", "address"])
        for i in sorted(SAMPLES):
            source = args.input / f"workbook{i}.xlsx"
            with ZipFile(source) as z:
                xml = z.read(WB)
                book = ET.fromstring(xml)
                items = book.findall(".//{*}definedName")
                pool = {e.get("name").upper() for e in items}
                bounds = {}
                hits = scan(z, pool, book, bounds, Counter()) if pool else set()
                counts, drop = summarize(items, hits)
                saved = ""
                if args.zip_helper and drop:
                    shutil.copyfile(source, args.root / "before" / source.name)
                    saved = probe(args.root, args.zip_helper, source, z, xml, items, drop)
                    for (sheet, _, _), (a, b, c, d) in sorted(bounds.items()):
                        ranges.writerow([i, sheet, f"{column(a)}{b}:{column(c)}{d}"])
                writer.writerow([i, *(counts[k] for k in FIELDS), saved])
                print(i, len(items), len(drop), flush=True)


if __name__ == "__main__":
    main()
