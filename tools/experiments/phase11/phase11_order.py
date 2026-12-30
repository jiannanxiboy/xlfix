"""Test whether only the allocation of shared indices affects the result."""
import os
from pathlib import Path
from zipfile import ZipFile, ZIP_DEFLATED
import re

RUNS = Path(os.environ.get("XLFIX_RUNS") or ".local/runs")

folder = RUNS / "phase11/probes"
pattern = re.compile(rb'(<f t="shared"(?: ref="[^"]+")? si=")(\d+)(")')

def reorder(data):
    ids = {}
    def change(m):
        if m[2] not in ids:
            assert b' ref=' in m[1]
            ids[m[2]] = str(len(ids)).encode()
        return m[1]+ids[m[2]]+m[3]
    out = pattern.sub(change, data)
    inverse = {v:k for k,v in ids.items()}
    assert len(inverse) == len(ids)
    assert pattern.sub(lambda m:m[1]+inverse[m[2]]+m[3],out) == data
    return out

with ZipFile(folder/'SHARED.xlsx') as src, ZipFile(folder/'ORDERED.xlsx','x',ZIP_DEFLATED,compresslevel=1) as dest:
    for name in src.namelist():
        raw = src.read(name)
        if re.fullmatch('xl/worksheets/sheet(6|8|9|10|15)[.]xml',name):
            raw = reorder(raw)
        dest.writestr(name,raw)
        del raw

part = 'xl/worksheets/sheet6.xml'
with ZipFile(folder/'PACK.xlsx') as a,ZipFile(folder/'SHARED.xlsx') as b,ZipFile(folder/'ONE.xlsx','x', ZIP_DEFLATED,compresslevel=1)as o:
    for n in a.namelist():
        d=a.read(n)
        if n==part:
            new=b.read(n)
            for i in range(3,67):
                cell = b'<c r="A%d"'%i
                def get(data):
                    j=data.index(cell)
                    return data[j:data.index(b'</c>',j)+4]
                d=d.replace(get(d),get(new),1)
            assert d.count(b'<f t="shared"')==64
        o.writestr(n,d)
