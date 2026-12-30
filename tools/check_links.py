"""Verify external link pruning directly against the original samples."""
from pathlib import Path
import sys
import re
import xml.etree.ElementTree as ET
from zipfile import ZipFile

def sheets(data):
    doc = ET.fromstring(data)
    names = [a.get("val") for a in doc.findall(".//{*}sheetName")]
    rows = doc.findall(".//{*}sheetData")
    assert len(names) == len(rows)
    pairs = []
    for i, row in enumerate(rows):
        assert int(row.attrib.pop("sheetId")) == i
        pairs.append((names[i], ET.tostring(row), len(row)))
    return pairs


def check_book(original, output):
    with ZipFile(original) as src, ZipFile(output) as dst:
        assert set(src.namelist()) == set(dst.namelist())
        removed = {}
        cells = 0
        references = {}
        for part in src.namelist():
            if part.endswith(".xml") and not part.startswith("xl/externalLinks/"):
                # The sample contains very large sheets. Carry incomplete
                # references across blocks without retaining the whole XML.
                with src.open(part) as stream:
                    tail = b""
                    while chunk := stream.read(4 << 20):
                        block = tail + chunk
                        for match in re.finditer(rb"\[(\d+)\]([^!<>]{1,150})!", block):
                            title = match[2].removesuffix(b"'").replace(b"''", b"'")
                            references.setdefault(int(match[1]), set()).add(title.decode())
                        tail = block[-256:]
        links = ET.fromstring(src.read("xl/_rels/workbook.xml.rels"))
        paths = {r.get("Id"): "xl/" + r.get("Target") for r in links}
        book = ET.fromstring(src.read("xl/workbook.xml"))
        order = [paths[next(iter(e.attrib.values()))] for e in book.findall(".//{*}externalReference")]
        assert src.read("xl/_rels/workbook.xml.rels") == dst.read("xl/_rels/workbook.xml.rels")
        after_book = ET.fromstring(dst.read("xl/workbook.xml"))
        assert order == [paths[next(iter(e.attrib.values()))] for e in after_book.findall(".//{*}externalReference")]
        for part in src.namelist():
            if not part.startswith("xl/externalLinks/"):
                continue
            a, b = src.read(part), dst.read(part)
            if a == b:
                continue
            index = order.index(part) + 1
            before, after = sheets(a), sheets(b)
            assert references[index] <= {s[0] for s in after}
            assert [s for s in before if s[2] or s[0] in references[index]] == after
            assert a.partition(b"<sheetNames>")[0] == b.partition(b"<sheetNames>")[0]
            assert a.partition(b"</sheetDataSet>")[2] == b.partition(b"</sheetDataSet>")[2]
            removed[part] = len(before) - len(after)
            cells += b.count(b"<cell ")
        return removed, cells


if __name__ == "__main__":
    output = Path(sys.argv[1] if len(sys.argv) > 1 else "repaired")
    for n, expected in [(8, 49171), (11, 29052), (14, 49171), (15, 1090)]:
        name = f"workbook{n}.xlsx"
        removed, cells = check_book(Path("sample") / name, output / name)
        assert sum(removed.values()) == expected, (name, removed)
        print(f"workbook{n} OK changed_parts={len(removed)} removed_empty={expected} retained_cells_in_changed_parts={cells}")
