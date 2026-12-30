"""Classify the five post-refactor samples without editing them.

Run from the repository root. Only aggregate counts go to stdout. The optional
workbook15 argument must be the experiment with only dead-names applied.
"""
import csv
import hashlib
import re
import sys
import xml.etree.ElementTree as ET
from collections import Counter, defaultdict
from pathlib import Path
from zipfile import ZipFile

sys.dont_write_bytecode = True
from check_dead_names import WB, blocks

TOKEN = re.compile(r'''"(?:""|[^"])*"|'(?:''|[^'])*'|\[[^\]]*\]|#[A-Za-z0-9/]+[!?]?|[\w.\\]+|[!"']''')
FORMULA = re.compile(rb'<(?:\w+:)?(?:f|formula[12]?|calculatedColumnFormula|totalsRowFormula|fmla|'
                     rb'FmlaLink|FmlaRange|FmlaMacro|FmlaPict|FmlaGroup)(?:\s[^>]*)?(?<!/)>([^<]*)</')
ATTR = re.compile(rb'\s(?:formula[12]?|refersTo|fmla(?:Link|Range)?|linkedCell|listFillRange|macro|location)="([^"]*)"'
                  rb'|<(?:\w+:)?(?:worksheetSource|queryTable)\b[^>]*?\sname="([^"]*)"'
                  rb'|<(?:\w+:)?cfvo\b[^>]*?\sval="([^"]*)"')
BUILTINS = {"SUM", "DATE", "YEAR", "ABS", "INDEX", "MONTH", "VLOOKUP"}


def category(name):
    if name.startswith(("_XLNM.", "_XLFN.", "_XLPM.", "_XLWS.", "_XLUDF.")):
        return "reserved"
    if len(name) <= 1:
        return "single"
    if not (name[0].isalpha() or name[0] in "_\\") or any(not (c.isalnum() or c in "_.\\") for c in name):
        return "unsupported"
    return "eligible"


def context(word, left, right):
    if word in BUILTINS and right.startswith("("):
        return "function"
    if re.fullmatch("[A-Z]{1,3}", word):
        if right.startswith("$") and right[1:2].isdigit():
            return "address"
        if re.match(r"^:\$?[A-Za-z]{1,3}(?![\w.$])", right) or re.search(r"(?<![\w.])\$?[A-Za-z]{1,3}:\$?$", left):
            return "address"
    return "possible"


def audit(z, expected_removals=None):
    book = ET.fromstring(z.read(WB))
    rels = {e.get("Id"): e.get("Target") for e in ET.fromstring(z.read("xl/_rels/workbook.xml.rels"))}
    sheets = book.findall(".//{*}sheet")
    titles = {e.get("name").upper(): str(j) for j, e in enumerate(sheets)}
    paths = {"xl/" + rels[next(v for k, v in e.items() if k.endswith("}id"))]: str(j)
             for j, e in enumerate(sheets)}
    rows = {(e.get("name").upper(), e.get("localSheetId")): e.text
            for e in book.iterfind(".//{*}definedName")}
    assert len(rows) == len(book.findall(".//{*}definedName"))
    other = {n for (n, s), t in rows.items() if t != "#REF!"}
    pure, hits = defaultdict(set), defaultdict(set)
    for (n, s), t in rows.items():
        if t == "#REF!":
            pure[n].add(s)

    def inspect(text, scope):
        if not text or text == "#REF!":
            return
        qualifier = scope
        for m in TOKEN.finditer(text):
            n = m[0].upper()
            if n == "!" or n.startswith('"'):
                continue
            left, right = text[:m.start()].rstrip(), text[m.end():].lstrip()
            if right.startswith("!"):
                qualifier = None if left.endswith(":") else titles.get(n.strip("'").replace("''", "'"))
                continue
            sheet, qualifier = qualifier, scope
            if n not in pure:
                continue
            targets = pure[n] if sheet is None else {sheet if sheet in pure[n] else None} & pure[n]
            for target in targets:
                hits[n, target].add(context(n, left, right))

    for (_, scope), t in rows.items():
        inspect(t, scope)
    for path in z.namelist():
        if path == WB or not path.endswith((".xml", ".vml")) or path.startswith("xl/externalLinks/"):
            continue
        for data in blocks(z, path):
            values = set(FORMULA.findall(data))
            # Most large row blocks are styled blanks with no relevant attributes.
            if path not in paths or any(k in data for k in (b"location=", b"formula", b"cfvo", b"fmla",
                                                            b"macro=", b"linkedCell=", b"listFillRange=", b"refersTo=")):
                for attrs in ATTR.findall(data):
                    values.update(v for v in attrs if v)
            for raw in values:
                t = ET.fromstring(b"<f>" + raw + b"</f>").text or ""
                inspect(t, paths.get(path))

    counts = Counter()
    for n, scopes in pure.items():
        for s in scopes:
            counts["pure"] += 1
            kind, uses = category(n), hits[n, s]
            if kind == "single":
                kind = "single_possible" if "possible" in uses else "single_address" if uses else "single_unseen"
            elif kind == "eligible":
                if n in other:
                    assert not uses
                    if s is None:
                        kind = "global_with_local"
                    elif rows.get((n, None)) == "#REF!":
                        kind = "sibling_with_broken_global"
                    else:
                        assert (n, None) in rows
                        kind = "local_with_different_global"
                else:
                    assert uses
                    kind = "possible" if "possible" in uses else "function" if "function" in uses else "address"
            if expected_removals is not None:
                planned = kind in {"address", "function", "global_with_local", "sibling_with_broken_global"}
                assert ((n, s) in expected_removals) == planned, kind
            counts[kind] += 1
    return counts


if __name__ == "__main__":
    with Path("docs/repaired.csv").open(encoding="utf-8-sig") as f:
        fixed = {r["file"]: r["output_sha256"] for r in csv.DictReader(f)}
    files = {i: Path(f"repaired/workbook{i}.xlsx") for i in (7, 8, 10, 11, 14)}
    if len(sys.argv) == 2:
        files[15] = Path(sys.argv[1])
    output = csv.writer(sys.stdout, lineterminator="\n")
    fields = ("pure", "reserved", "unsupported", "single_unseen", "single_address", "single_possible",
              "local_with_different_global", "global_with_local", "sibling_with_broken_global",
              "possible", "address", "function")
    output.writerow(["sample", *fields])
    for i, path in files.items():
        if i != 15:
            with path.open("rb") as f:
                assert hashlib.file_digest(f, "sha256").hexdigest() == fixed[path.name]
        with ZipFile(path) as z:
            counts = audit(z)
        assert counts["pure"] == sum(counts[k] for k in fields[1:])
        output.writerow([i, *(counts[k] for k in fields)])
        sys.stdout.flush()
