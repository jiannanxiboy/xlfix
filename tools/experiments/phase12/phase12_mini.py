"""Controlled opening tests. Only use disposable packages from sample 13."""
import os
from pathlib import Path
from zipfile import ZipFile, ZIP_DEFLATED
import re

RUNS = Path(os.environ.get("XLFIX_RUNS") or ".local/runs")

root = RUNS / "phase12"
folder = root / 'probes'
folder.mkdir(exist_ok=True, parents=True)
src = RUNS / "phase11/probes"
sheet = 'xl/worksheets/sheet6.xml'
with ZipFile(src/'PACK.xlsx') as pack:
    data = pack.open(sheet).read(100000).split(b'<row r="67"')[0]
    assert data.endswith(b'</row>') and data.count(b'<row ') == 66
    data = data.replace(b'A1:U63159',b'A1:U66') + b'</sheetData></worksheet>'

def variant(kind, length):
    def change(m):
        r = int(m[2])
        if r >= 3 + length:
            return m[0]
        expr = m[3]
        prefix = m[1]
        if kind == 'LOCAL':
            expr = re.sub(rb'\[3\][^!]*!',b'',expr)
        if kind == 'QUOTED':
            expr = re.sub(rb'(\[3\][^!]*)!',rb"'\1'!",expr)
        if kind == 'BOUNDED':
            expr = expr.replace(b'$B:$C', b'$B$1:$C$338')
        if kind == 'NOCACHE':
            prefix = re.sub(rb' t="[^"]+"',b'',prefix)
        if r == 3:
            tag = b'<f t="shared" ref="A3:A%d" si="0">'%(length+2) + expr + b'</f>'
        else:
            tag = b'<f t="shared" si="0"/>'
        return prefix + tag + (m[4] if kind!='NOCACHE' else b'')+b'</c>'
    out, n = re.subn(rb'(<c r="A(\d+)"[^>]*(?<!/)>)<f>(VLOOKUP\([^<]+)</f>(<v>[^<]*</v>)</c>',change,data)
    assert n==64 and out.count(b'<f t="shared"') == length
    return out

with ZipFile(src/'EMPTY.xlsx') as empty:
    for kind, count in [('CONTROL',0),('EXT64',64),('EXT2',2),('LOCAL',2),('QUOTED',2),
                        ('BOUNDED',2),('NOCACHE',2)]:
        with ZipFile(folder/(kind+'.xlsx'),'x',ZIP_DEFLATED,compresslevel=1) as out:
            for n in empty.namelist():
                out.writestr(n,variant(kind,count) if n==sheet else empty.read(n))
