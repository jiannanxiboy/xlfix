"""Development contrasts for sample 13. Intentionally destructive variants stay in the local experiment directory."""
import os
from pathlib import Path
from zipfile import ZipFile, ZIP_DEFLATED
import re
import hashlib
import csv
import shutil
import xml.etree.ElementTree as ET

RUNS = Path(os.environ.get("XLFIX_RUNS") or ".local/runs")

root = RUNS / "phase11"
probes = root / "probes"
source = Path("sample/workbook13.xlsx")
expected = os.environ["XLFIX_WORKBOOK13_SHA256"]
assert hashlib.sha256(source.read_bytes()).hexdigest() == expected
probes.mkdir(parents=True, exist_ok=True)
base = probes / "BASE.xlsx"
if not base.exists():
    shutil.copyfile(source, base)
assert hashlib.sha256(base.read_bytes()).hexdigest() == expected
counts = {int(r['sheet']): r for r in csv.DictReader((root / 'sheets.csv').open())}

def named_styles(data):
    tree = ET.fromstring(data)
    ids = {int(n.get('xfId')) for n in tree.find('{*}cellXfs')}
    assert ids == set(range(4))
    for part in (b"cellStyleXfs", b"cellStyles"):
        prefix = b'<' + part + b' count="9917">'
        head, rest = data.split(prefix)
        body, end = rest.split(b'</' + part + b'>')
        if part == b'cellStyles':
            entries = re.findall(rb'<cellStyle [^>]*/>', body)
            keep = [v for v in entries if int(re.search(rb' xfId="(\d+)"', v)[1]) in ids]
        else:
            entries = re.findall(rb'<xf [^>]*?/>|<xf [^>]*>.*?</xf>', body)
            keep = entries[:4]
        assert len(entries) == 9917 and b''.join(entries) == body and len(keep) == 4
        data = head + prefix.replace(b'9917', b'4') + b''.join(keep) + b'</' + part + b'>' + end
    return data

def transform(xml, i, mode):
    if b'<sheetData/>' in xml:
        return xml
    header, middle = xml.split(b'<sheetData>')
    rows, tail = middle.split(b'</sheetData>')
    if mode == 'EMPTY' or (mode == 'REST' and i in (10,15)):
        return header + b'<sheetData/>' + tail
    result = bytearray(header + b'<sheetData>')
    start = 0
    formulas = styled = 0
    while start < len(rows):
        cut = rows.find(b'</row>', start + (4<<20))
        end = len(rows) if cut < 0 else cut+6
        block = rows[start:end]
        block, n = re.subn(rb'<f(?: [^>]*)?(?<!/)>(?:[^<]*)</f>|<f(?: [^>]*)?/>', b'', block)
        formulas += n
        if mode in ('PLAIN','REST'):
            block, n = re.subn(rb'(<c r="[A-Z]+\d+") s="\d+"', rb'\1', block)
            styled += n
        result.extend(block)
        start = end
    result.extend(b'</sheetData>' + tail)
    assert formulas == int(counts[i]['formulas'])
    assert styled == (0 if mode == 'CACHE' else int(counts[i]['styled']))
    assert result.count(b'<v>') == int(counts[i]['values'])
    assert result.count(b'<c ') == int(counts[i]['cells'])
    return result

def make(z, mode):
    target = probes / (mode + '.xlsx')
    clear = mode not in ('PACK','NAMES')
    with ZipFile(target, 'x', ZIP_DEFLATED, compresslevel=1) as dst:
        for name in z.namelist():
            if clear and name == 'xl/calcChain.xml':
                continue
            data = z.read(name)
            sheet = re.fullmatch(r'xl/worksheets/sheet(\d+).xml', name)
            if name == 'xl/styles.xml' and mode == 'NAMES':
                data = named_styles(data)
            if clear and name in ('xl/_rels/workbook.xml.rels','[Content_Types].xml'):
                data, n = re.subn(rb'<(?:Relationship|Override) [^>]*calcChain\.xml"[^>]*/>', b'', data)
                assert n == 1
            if sheet and clear and mode != 'CHAIN':
                data = transform(data, int(sheet[1]), mode)
            dst.writestr(name, data)
            del data
    with ZipFile(target) as check:
        assert check.testzip() is None
        assert check.read('xl/workbook.xml') == z.read('xl/workbook.xml')
        assert check.read('xl/sharedStrings.xml') == z.read('xl/sharedStrings.xml')
    print(mode, target.stat().st_size, flush=True)

if __name__=='__main__':
    with ZipFile(source) as z:
        for mode in ('NAMES','PACK','CHAIN','EMPTY','CACHE','PLAIN','REST'):
            make(z,mode)
