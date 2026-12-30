"""Record structural counts from trusted local inputs, without names, paths or cell content."""
import argparse
import csv
import hashlib
import os
import re
import shutil
import xml.etree.ElementTree as ET
from pathlib import Path
from zipfile import ZipFile

DEFAULT = Path(os.environ.get("XLFIX_RUNS") or ".local/runs") / "open-cost"
SAMPLES = (8, 11, 13, 14, 15)
BOOK = "xl/workbook.xml"
RELS = "xl/_rels/workbook.xml.rels"
RID = "{http://schemas.openxmlformats.org/officeDocument/2006/relationships}id"
CHAIN = "xl/calcChain.xml"
SHEET = re.compile(r"xl/worksheets/sheet(\d+)\.xml")
LINK = re.compile(r"xl/externalLinks/externalLink(\d+)\.xml")
FORMULA = re.compile(rb"<f(?: [^>]*)?/>|<f(?: [^>]*)?>([^<]*)</f>")
BLANK = re.compile(rb'<c [^>]+/>')
NAME = re.compile(rb'<definedName ([^>]+)>([^<]*)</definedName>')
CELL_FORMULA = re.compile(rb'<c r="([A-Z]+)(\d+)"[^>]*><f( [^>]*)?>([^<]*)</f>')
FOCUS = {(11, 12): ("array",), (11, 37): ("xlookup", "sumifs", "countifs"),
         **{(13, sheet): ("lookup3",) for sheet in (6, 8, 9, 10, 15)}}


def locations(sample, sheet, xml):
    """Locate only the formula families timed in isolation, without recording any formula text."""
    result = {}
    for m in CELL_FORMULA.finditer(xml):
        col, r, attrs, expr = m.groups()
        for kind in FOCUS[sample, sheet]:
            if kind == "array":
                match = b't="array"' in (attrs or b"")
            elif kind == "lookup3":
                match = b"VLOOKUP(" in expr and b"[3]" in expr
            else:
                match = kind.upper().encode() + b"(" in expr and re.search(rb"\[\d+\]", expr)
            if not match:
                continue
            row = int(r)
            pos = result.setdefault((kind, col), dict(sample=sample, sheet=sheet, family=kind,
                                    column=col.decode(), first=row, last=0, runs=0, count=0))
            if row <= pos["last"]:
                raise ValueError("Unexpected order of formula records")
            pos["runs"] += not pos["count"] or row > pos["last"] + 1
            pos["last"] = row
            pos["count"] += 1
    return list(result.values())


def digest(file):
    with file.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def write_csv(file, rows):
    with file.open("x", encoding="utf-8", newline="") as out:
        writer = csv.DictWriter(out, fieldnames=list(rows[0]), lineterminator="\n")
        writer.writeheader()
        writer.writerows(rows)


def name_kind(attrs, text):
    if re.search(rb'name="_(?:xlnm|xlfn|xlpm)\.', attrs):
        return "reserved"
    if text == b"#REF!":
        return "broken"
    if text.startswith(b"{"):
        return "array"
    if text.startswith((b'"', b'&quot;')):
        return "text"
    return "other"


def sheet_counts(sample, index, data):
    dim = re.search(rb'<dimension ref="([^"]+)"', data)
    row = dict(sample=sample, sheet=index, dimension=dim[1].decode() if dim else "",
               xml_bytes=len(data), rows=data.count(b"<row "), cells=data.count(b"<c "),
               empty_cells=data.count(b"<c ") - data.count(b"</c>"), v=data.count(b"<v>"),
               col_ranges=data.count(b"<col "), formulas=0, bodies=0, formula_bytes=0,
               shared=data.count(b't="shared"'), shared_bodies=0, array=data.count(b't="array"'), array_bytes=0,
               external_text=0, external_tokens=0, vlookup=0, xlookup=0, sumifs=0, countifs=0, lookup3=0)
    for match in FORMULA.finditer(data):
        row["formulas"] += 1
        text = match[1] or b""
        row["bodies"] += bool(text)
        row["formula_bytes"] += len(text)
        if text and b't="shared"' in match[0]:
            row["shared_bodies"] += 1
        if b't="array"' in match[0]:
            row["array_bytes"] += len(text)
        indices = re.findall(rb"\[\d+\]", text)
        row["external_text"] += bool(indices)
        row["external_tokens"] += len(indices)
        for key in ("vlookup", "xlookup", "sumifs", "countifs"):
            row[key] += key.upper().encode() + b"(" in text
        row["lookup3"] += b"VLOOKUP(" in text and b"[3]" in text
    assert row["formulas"] == sum(data.count(t) for t in (b"<f>", b"<f ", b"<f/>"))
    assert row["shared_bodies"] <= row["shared"]
    return row


def inventory(root):
    inputs = root / "inputs"
    if not inputs.exists():
        inputs.mkdir(parents=True)
        shutil.copyfile("docs/repaired.csv", inputs / "repaired.csv")
        for sample in SAMPLES:
            shutil.copyfile(f"repaired/workbook{sample}.xlsx", inputs / f"workbook{sample}.xlsx")
    with (inputs / "repaired.csv").open(encoding="utf-8-sig") as f:
        manifest = {r["file"]: r for r in csv.DictReader(f)}
    books, sheets = [], []
    for sample in SAMPLES:
        file = inputs / f"workbook{sample}.xlsx"
        sha = digest(file)
        if manifest[file.name]["output_sha256"] != sha:
            raise ValueError(f"Unexpected input {file.name}")
        with ZipFile(file) as z:
            if sample == 13:
                ext = z.read("xl/externalLinks/externalLink3.xml")
                assert max(map(int, re.findall(rb'<row r="(\d+)"', ext))) == 338
            wb = z.read(BOOK)
            xml = ET.fromstring(wb)
            calc = xml.find("{*}calcPr")
            rels = {n.get("Id"): "xl/" + n.get("Target") for n in ET.fromstring(z.read(RELS))}
            for k, sheet in enumerate(xml.find("{*}sheets"), 1):
                part = rels[sheet.get(RID)]
                assert part == f"xl/worksheets/sheet{k}.xml"
                sheets.append(sheet_counts(sample, k, z.read(part)))
            kinds = [name_kind(*m.groups()) for m in NAME.finditer(wb)]
            assert len(kinds) == len(xml.find("{*}definedNames"))
            links = [z.read(p) for p in z.namelist() if LINK.fullmatch(p)]
            assert len(links) == len(xml.find("{*}externalReferences"))
            for k, ref in enumerate(xml.find("{*}externalReferences"), 1):
                assert rels[ref.get(RID)] == f"xl/externalLinks/externalLink{k}.xml"
            entry = dict(sample=sample, sha256=sha, bytes=file.stat().st_size,
                         inflated=sum(p.file_size for p in z.infolist()),
                         mode=calc.get("calcMode", "auto"), calc_id=calc.get("calcId"),
                         chain=int(CHAIN in z.namelist()), names=len(kinds),
                         reserved=kinds.count("reserved"), broken=kinds.count("broken"),
                         text=kinds.count("text"), arrays=kinds.count("array"),
                         links=len(links), link_sheets=sum(p.count(b"<sheetName ") for p in links),
                         link_cells=sum(p.count(b"<cell ") for p in links))
            for key in ("rows", "cells", "empty_cells", "v", "formulas", "bodies",
                        "external_text", "external_tokens", "lookup3"):
                entry[key] = sum(r[key] for r in sheets if r["sample"] == sample)
            books.append(entry)
            print(sample, entry, flush=True)
    with ZipFile(inputs / "workbook8.xlsx") as left, ZipFile(inputs / "workbook14.xlsx") as right:
        assert set(left.namelist()) == set(right.namelist())
        diff = [k for k in left.namelist() if left.read(k) != right.read(k)]
        assert len(diff) == 18 and all(k.startswith("xl/externalLinks/_rels/") for k in diff)
    write_csv(root / "books.csv", books)
    write_csv(root / "sheets.csv", sheets)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--root", type=Path, default=DEFAULT)
    if not __debug__:
        parser.error("Do not disable validation with -O")
    inventory(parser.parse_args().root)
