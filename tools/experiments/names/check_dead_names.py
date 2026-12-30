"""Verify selected optimize samples against both the original and the old output.
Print only aggregates. Optionally prepare rectangular Excel checks covering every formula.
"""
import os
import argparse
import csv
import hashlib
import re
import xml.etree.ElementTree as ET
from contextlib import ExitStack
from pathlib import Path
from zipfile import ZipFile

RUNS = Path(os.environ.get("XLFIX_RUNS") or ".local/runs")

WB = "xl/workbook.xml"
CELL = re.compile(rb'<c r="([A-Z]+)(\d+)"[^>]*><f[ >/]')
FORMULA = re.compile(rb'<(?:\w+:)?(?:f|formula[12]?|calculatedColumnFormula|totalsRowFormula)'
                     rb'(?:\s[^>]*)?(?<!/)>([^<]*)</')
WORD = re.compile(r"(?:(?:'((?:[^']|'')+)'|([\w.]+))!)?([\w.\\]+)")
DEFINITION = re.compile(rb'<definedName [^>]*>[^<]*</definedName>')


def definitions(data):
    items = [(e.get("name").casefold(), e.get("localSheetId"), e.text)
             for e in ET.fromstring(data).iterfind(".//{*}definedName")]
    result = {(n, s): t for n, s, t in items}
    assert len(result) == len(items)
    return result


def blocks(z, name):
    with z.open(name) as f:
        tail = b""
        while chunk := f.read(4 << 20):
            data = tail + chunk
            end = data.rfind(b"</row>") + 6
            if end < 6:
                tail = data
                continue
            yield data[:end]
            tail = data[end:]
        yield tail


def column(i):
    if i == 0:
        return ""
    return column((i-1)//26) + chr(65 + (i-1) % 26)


def check(i, src, old, new, writer, allow_single=False, probes=None):
    assert old.namelist() == new.namelist() == src.namelist()
    for path in old.namelist():
        if path != WB:
            assert old.getinfo(path).file_size == new.getinfo(path).file_size
            with old.open(path) as a, new.open(path) as b:
                assert hashlib.file_digest(a, "sha256").digest() == hashlib.file_digest(b, "sha256").digest(), path
    xml = src.read(WB)
    before, prior, after = map(definitions, (xml, old.read(WB), new.read(WB)))
    gone = before.keys() - after.keys()
    assert after.keys() <= prior.keys() <= before.keys()
    assert all((allow_single or len(k[0]) > 1) and not k[0].startswith(("_xlnm.", "_xlfn."))
               for k in gone)
    compounds = {k for k in gone if before[k] != "#REF!"}
    assert not compounds or probes is not None, "Use --probe-compounds and check the list in Excel"
    assert all("#REF!" in before[k] and prior.get(k) == before[k] for k in compounds)
    # No deletion may expose a different global definition. Unrelated local
    # definitions matter only for the stricter single-character option.
    singles = {}
    for (n, s), v in before.items():
        if len(n) == 1:
            singles.setdefault(n, set()).add(v)
    for n, scope in gone:
        if scope is not None and (n, None) in after:
            assert after[n, None] == before[n, scope]
        if len(n) == 1:
            assert len(singles[n]) == 1
    # Every retained definition and all non-name XML must be identical, including order.
    keys = iter(before)
    expected = DEFINITION.sub(lambda m: b"" if next(keys) in gone else m[0], xml)
    assert next(keys, None) is None and expected == new.read(WB)

    wb = ET.fromstring(xml)
    rels = {e.attrib["Id"]: e.attrib["Target"] for e in ET.fromstring(src.read("xl/_rels/workbook.xml.rels"))}
    sheets = list(wb.iterfind(".//{*}sheet"))
    for n, scope in sorted(compounds, key=str):
        # Probe globals on a sheet where no local definition shadows them.
        sheet = int(scope) if scope is not None else next(
            j for j in range(len(sheets)) if (n, str(j)) not in prior)
        probes.writerow([i, sheet + 1, n])
    titles = {e.get("name").casefold(): str(j) for j, e in enumerate(sheets)}
    paths = {"xl/" + rels[next(v for k, v in e.items() if k.endswith("}id"))]: str(j)
             for j, e in enumerate(sheets)}
    removed = {n for n, s in gone}
    bad = set()

    def inspect(expr, scope):
        expr = re.sub(r'''"(?:[^"]|"")*"|'(?:[^']|'')+'!(?=[#$])''', " ", expr.casefold())
        # Leave a numeric operand so the tokenizer consumes the full sheet
        # qualifier, including whitespace, instead of treating its words as names.
        expr = re.sub(r"#n/a\b", "0", expr)
        expr = re.sub(r"(?<![\w.])\$?[a-z]{1,3}:\$?[a-z]{1,3}(?![\w.$])", "0", expr)
        expr = re.sub(r"(?<![\w.])\$?[a-z]{1,3}\$[0-9]+(?![\w.])", "0", expr)
        for m in WORD.finditer(expr):
            n = m[3]
            if n not in removed:
                continue
            title = m[1] or m[2]
            if expr[m.end():m.end()+1] in ("?", "!"):
                continue
            if not title and expr[m.end():].startswith("(") and n in {
                    "sum", "date", "year", "abs", "index", "month", "vlookup"}:
                continue
            context = titles.get(title.replace("''", "'")) if title else scope
            if context is None:
                bad.add(n)
            elif (n, context if (n, context) in before else None) in gone:
                bad.add(n)

    # References in definitions removed by the same action also disappear.
    for (_, scope), expr in after.items():
        if expr and expr != "#REF!":
            inspect(expr, scope)
    cells = 0
    for path in src.namelist():
        if path == WB or not path.endswith((".xml", ".vml")) or path.startswith("xl/externalLinks/"):
            continue
        scope = paths.get(path)
        bounds = {}
        for data in blocks(src, path):
            if scope is not None:
                assert len(CELL.findall(data)) == len(re.findall(rb"<f[ />]", data)), path
                for m in CELL.finditer(data):
                    cells += 1
                    col = 0
                    for c in m[1]:
                        col = col * 26 + c - 64
                    row = int(m[2])
                    b = bounds.setdefault((row//1024, col//64), [col, row, col, row])
                    b[:] = min(b[0], col), min(b[1], row), max(b[2], col), max(b[3], row)
            for raw in set(FORMULA.findall(data)):
                inspect(ET.fromstring(b"<f>" + raw + b"</f>").text or "", scope)
        for left, top, right, bottom in bounds.values():
            writer.writerow([i, int(scope)+1, f"{column(left)}{top}:{column(right)}{bottom}"])
    print(i, "original", len(before), "previous", len(prior), "new", len(after),
          "removed_compounds", len(compounds),
          "remaining_ref", sum(v == "#REF!" for v in after.values()), "formula_cells", cells,
          "suspect_keys", len(bad), flush=True)
    assert cells and not bad, i


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--root", type=Path, default=RUNS / "dead-v2")
    parser.add_argument("--new", type=Path, default=Path("repaired"))
    parser.add_argument("--samples", type=int, nargs="+", default=[7, 8, 10, 11, 14])
    parser.add_argument("--allow-single", action="store_true", help="verify an explicit single-char-names plan")
    parser.add_argument("--probe-compounds", action="store_true",
                        help="write local names for dead_names_excel.ps1 -Compare -ProbeCompounds")
    args = parser.parse_args()
    with (args.root / "before.csv").open() as f:
        manifest = {r["file"]: r for r in csv.DictReader(f)}
    with ExitStack() as stack:
        stream = stack.enter_context((args.root / "ranges.csv").open("w", newline=""))
        probes = None
        if args.probe_compounds:
            probes = csv.writer(stack.enter_context(
                (args.root / "compounds.csv").open("w", encoding="utf-8-sig", newline="")))
            probes.writerow(["sample", "sheet", "token"])
        writer = csv.writer(stream)
        writer.writerow(["sample", "sheet", "address"])
        for i in args.samples:
            name = f"workbook{i}.xlsx"
            old = args.root / "before" / name
            for path, key in [(old, "output_sha256"), (Path("sample") / name, "sample_sha256")]:
                with path.open("rb") as f:
                    assert hashlib.file_digest(f, "sha256").hexdigest() == manifest[name][key]
            with ZipFile(Path("sample") / name) as src, ZipFile(old) as before, ZipFile(args.new / name) as new:
                check(i, src, before, new, writer, args.allow_single, probes)


if __name__ == "__main__":
    main()
