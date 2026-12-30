"""Independent, byte-for-byte verification of blank cleanup on the sample set.

The tests reconstruct each output row using explicit addresses, separately
from the Rust classifier. The workbook and original style defaults must survive.
"""
from pathlib import Path
from functools import lru_cache
import re
import sys
from zipfile import ZipFile


def letters(x):
    return letters((x-1)//26) + bytes([65+(x-1)%26]) if x else b""


def sections(stream):
    head, rest = stream.read(1 << 20).split(b"<sheetData>", 1)
    yield head
    while True:
        rows = rest.split(b"</row>")
        yield from rows[:-1]
        chunk = stream.read(1 << 20)
        rest = rows[-1] + chunk
        if not chunk:
            assert rest.startswith(b"</sheetData>")
            yield rest
            return


@lru_cache(maxsize=24)
def stripe(lo, end, style):
    return b"".join(b'<c r="%s#" s="%s"/>' % (letters(x), style) for x in range(lo, end))


def check_sheet(original, fixed, sheet):
    before, after = sections(original), sections(fixed)
    assert next(before) == next(after)  # dimension, all column defaults, widths, etc.
    # Exact source templates are independent of the engine's run detector.
    counts = {5: 15717451, 12: 2089044, 8: 27615680, 13: 20495321}
    bottom = {5: 64690, 12: 1046116, 8: 1689, 13: 1254}[sheet]
    deleted = 0
    for n, row in enumerate(before, 1):
        if row.startswith(b"</sheetData>"):
            assert n == bottom+1
            assert row == next(after) and next(after, None) is None
            break
        assert row.startswith(b'<row r="%d"' % n)
        if sheet == 12 and 1594 <= n <= 1046115:
            # Excel shares the cached spans hint across 16-row blocks.
            span = b"1:30" if n <= 1600 else b"7:8"
            assert row == (b'<row r="%d" spans="%s"><c r="G%d" s="1065"/>'
                           b'<c r="H%d" s="1065"/>' % (n, span, n, n)), n
            deleted += 2
            continue
        expected = row
        if sheet == 5 and 1 < n < bottom:
            start = 14 if n == 2 else 13 if n <= 867 else 11
            suffix = stripe(start, 254, b"1065").replace(b'#', str(n).encode())
            assert row.endswith(suffix)
            expected = row[:-len(suffix)].replace(b' spans="1:253"', b'', 1)
            deleted += 254 - start
        if sheet in (8, 13) and n > 1:
            start = 12 if sheet == 8 else 15
            r = str(n).encode()
            end = row.index(b'<c r="XER')
            xf = re.match(rb'<c r="XER\d+" s="(\d+)"/>', row[end:])[1]
            tail = stripe(start, 16372, xf).replace(b'#',r)
            assert row[end-len(tail):end] == tail, (sheet, n)
            expected = row[:end-len(tail)].replace(b' spans="1:16372"', b'', 1) + row[end:]
            deleted += 16372-start
        assert expected == next(after), (sheet, n)
    else:
        raise AssertionError("missing sheetData end")
    assert deleted == counts[sheet]
    return deleted


def same(original, fixed):
    while True:
        block = original.read(1 << 20)
        assert block == fixed.read(1 << 20)
        if not block:
            break


if __name__ == "__main__":
    output = Path(sys.argv[1] if len(sys.argv) > 1 else "repaired")
    for book in (8, 14, 15):
        name = f"workbook{book}.xlsx"
        with ZipFile(Path("sample") / name) as a, ZipFile(output / name) as b:
            assert a.namelist() == b.namelist()
            for part in a.namelist():
                if not part.startswith("xl/worksheets/") and part != "xl/styles.xml":
                    continue
                with a.open(part) as f, b.open(part) as g:
                    m = re.fullmatch(r"xl/worksheets/sheet(\d+)\.xml", part)
                    if m and int(m[1]) in ((5,12) if book == 15 else (8,13)):
                        print(name, part, check_sheet(f, g, int(m[1])), flush=True)
                    else:
                        same(f, g)
            print(name, "OK", flush=True)
