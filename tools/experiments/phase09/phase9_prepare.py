"""Offline, sample-specific experiment. Writes only into a fresh local directory."""
import os
from pathlib import Path
import hashlib
import re
import shutil
from zipfile import ZipFile, ZIP_DEFLATED

RUNS = Path(os.environ.get("XLFIX_RUNS") or ".local/runs")

SRC = Path("sample/workbook15.xlsx")
SHEET = "xl/worksheets/sheet5.xml"
ROOT = RUNS / "phase9/probes"
assert hashlib.sha256(SRC.read_bytes()).hexdigest() == os.environ["XLFIX_WORKBOOK15_SHA256"]
ROOT.mkdir(parents=True, exist_ok=True)
if any(ROOT.iterdir()):
    raise FileExistsError(f"Expected empty experiment directory: {ROOT}")
shutil.copyfile(SRC, ROOT / "BASE.xlsx")


def col(i):
    return (col((i-1)//26) + bytes([65 + (i-1)%26])) if i else b""


def pattern(width):
    return b"".join(b'<c r="%s#" s="%d"/>' % (col(i), 1070 if 8 <= i <= 10 else 1065)
                    for i in range(1, width + 1))


def shift_columns(header, all_columns):
    group = b'<col min="14" max="256" width="9" style="305"/>'
    assert header.count(group) == 1
    if all_columns:
        def adjust(m):
            a, b = map(int, m.group(1, 2))
            if b > 13:
                return m[0]
            assert b < 8 or a > 10 or 8 <= a <= b <= 10
            style = b"1070" if 8 <= a <= 10 else b"1065"
            return re.sub(rb'style="[0-9]+"', b'style="' + style + b'"', m[0])
        header = re.sub(rb'<col min="(\d+)" max="(\d+)" [^>]*/>', adjust, header)
    return header.replace(group, b'<col min="14" max="253" width="9" style="1065"/>'
                                 b'<col min="254" max="256" width="9" style="305"/>')


with ZipFile(SRC) as source:
    raw = source.read(SHEET)
    start = raw.index(b'<row r="868"')
    end = raw.index(b'</sheetData>')
    header, footer = raw[:start], raw[end:]
    # Every byte of the tail must match. Includes coordinates, row attributes,
    # exact column order, style IDs and absence of extra cells or child nodes.
    row = b'<row r="#" spans="1:253">' + pattern(253) + b'</row>'
    narrow = b'<row r="#">' + pattern(13) + b'</row>'
    by_row = (b'<row r="#" s="1065" customFormat="1">' +
              pattern(10)[len(pattern(7)):] + b'</row>')
    keep, inherit = bytearray(), bytearray()
    offset = start
    for i in range(868, 64691):
        r = str(i).encode()
        original = row.replace(b"#", r)
        assert raw.startswith(original, offset)
        offset += len(original)
        if i < 64690:
            keep.extend(narrow.replace(b"#", r))
            inherit.extend(by_row.replace(b"#", r))
    assert offset == end
    anchor = original
    cases = {
        "PACK": raw,
        "DROP": header.replace(b'A1:IS64690', b'A1:IS867') + footer,
        "KEEP": header + keep + anchor + footer,
        "ROW": header + inherit + anchor + footer,
        "COL": shift_columns(header, False) + keep + anchor + footer,
        "FULL": shift_columns(header, True) + anchor + footer,
    }
    for name, xml in cases.items():
        dst = ROOT / (name + ".xlsx")
        with ZipFile(dst, "x", ZIP_DEFLATED, compresslevel=6) as out:
            for entry in source.infolist():
                out.writestr(entry.filename, xml if entry.filename == SHEET else source.read(entry))
        with ZipFile(dst) as verify:
            assert verify.namelist() == source.namelist()
            for file in verify.namelist():
                assert verify.read(file) == (xml if file == SHEET else source.read(file))
            print(name, len(xml), dst.stat().st_size, verify.getinfo(SHEET).compress_size,
                  xml.count(b"<c "), xml.count(b"<v>"), flush=True)
