"""Sample-13-only shared formula experiment. Verify expansion against every source byte."""
import os
from collections import defaultdict
from pathlib import Path
from zipfile import ZipFile, ZIP_DEFLATED
import csv
import re

RUNS = Path(os.environ.get("XLFIX_RUNS") or ".local/runs")

root = RUNS / "phase11"
probes = root / "probes"
# Only match a same-row lookup with a relative lookup key and absolute external columns.
expr = re.compile(rb'<c r="([A-Z]+)(\d+)"[^>]*(?<!/)><f>VLOOKUP\(([A-Z]+)(\d+),(\[3\][^!<>]+!\$B:\$[BC],[12],0)\)</f>')
shared = re.compile(rb'<c r="([A-Z]+)(\d+)"[^>]*(?<!/)><f t="shared"(?: ref="([A-Z]+)(\d+):([A-Z]+)(\d+)")? si="(\d+)"(?:/>|>([^<]*)</f>)')

def compress(data):
    first_id = max(map(int, re.findall(rb'<f [^>]* si="(\d+)"', data)), default=-1) + 1
    si = first_id
    groups = defaultdict(list)
    hits = 0
    for m in expr.finditer(data):
        col, row, key, target, tail = m.groups()
        if row != target or tail.split(b"!")[1] not in (b"$B:$C,2,0", b"$B:$B,1,0"):
            continue
        r = int(row)
        hits += 1
        runs = groups[col]
        if runs and runs[-1][1]+1 == r and runs[-1][2:] == [key, tail] and r-runs[-1][0] < 64:
            runs[-1][1] = r
        else:
            runs.append([r,r,key,tail])
    patch = {}
    changed = 0
    for col, runs in groups.items():
        for a,b,key,tail in runs:
            if a != b:
                patch[col,a] = (b,si)
                si += 1
                changed += b-a+1
    active = {}
    buf = bytearray()
    pos = 0
    for m in expr.finditer(data):
        col,r = m[1], int(m[2])
        if (col,r) in patch:
            end,k = active[col] = patch[col,r]
            tag = b'<f t="shared" ref="%s%d:%s%d" si="%d">' % (col,r,col,end,k)
        elif col in active and r <= active[col][0]:
            tag = b'<f t="shared" si="%d"/>' % active[col][1]
        else:
            continue
        at = data.index(b'<f>', m.start(), m.end())
        buf.extend(data[pos:at])
        buf.extend(tag)
        pos = at+3 if (col,r) in patch else m.end()
    buf.extend(data[pos:])
    # Independent expansion of the generated master/follower records.
    masters = {}
    n = pos = before = 0
    for m in shared.finditer(buf):
        k = int(m[7])
        if k < first_id:
            continue
        col,r = m[1],int(m[2])
        if m[8]:
            assert k not in masters and col == m[3] == m[5] and r == int(m[4])
            key,ref,tail = re.fullmatch(rb'VLOOKUP\(([A-Z]+)(\d+),(.*)\)',m[8]).groups()
            assert r == int(ref)
            masters[k] = [col, r, int(m[6]), key, tail]
        master = masters[k]
        assert master[0] == col and master[1] == r <= master[2]
        master[1] += 1
        at = buf.index(b'<f ',m.start(),m.end())
        assert data.startswith(buf[pos:at], before)
        before += at-pos
        original = b'<f>VLOOKUP(%s%d,%s)</f>' % (master[3], r, master[4])
        assert data.startswith(original,before)
        before += len(original)
        pos = m.end()
        n += 1
    assert buf[pos:] == data[before:] and changed == n
    assert all(x[1] == x[2]+1 for x in masters.values())
    return buf, hits, n, len(masters)

with ZipFile(probes/"PACK.xlsx") as z, ZipFile(probes/"SHARED.xlsx","x",ZIP_DEFLATED,compresslevel=1) as out, (root/"shared.csv").open("w",newline="") as log:
    w = csv.writer(log,lineterminator="\n")
    w.writerow(["sheet","matched","shared_cells","groups","original_xml","shared_xml"])
    for name in z.namelist():
        data = z.read(name)
        m = re.fullmatch(r'xl/worksheets/sheet(6|8|9|10|15)\.xml',name)
        if m:
            size = len(data)
            data, hits, cells, groups = compress(data)
            w.writerow([m[1],hits,cells,groups,size,len(data)])
            print(m[1],hits,cells,groups,flush=True)
            log.flush()
        out.writestr(name, data)
        del data
