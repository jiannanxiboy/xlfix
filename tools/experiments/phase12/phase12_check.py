"""Check controlled variants and export only aggregate results."""
import os
from pathlib import Path
from zipfile import ZipFile
from statistics import median
import csv
import hashlib
import re
import xml.etree.ElementTree as ET

RUNS = Path(os.environ.get("XLFIX_RUNS") or ".local/runs")

root = RUNS / "phase12"
folder = root / "probes"
base = RUNS / "phase11/probes/PACK.xlsx"
src = Path("sample/workbook13.xlsx")
assert hashlib.sha256(src.read_bytes()).hexdigest() == os.environ["XLFIX_WORKBOOK13_SHA256"]
parts={f"xl/worksheets/sheet{i}.xml" for i in (6,8,9,10,15)}
with ZipFile(src) as original,ZipFile(base) as pack:
    assert pack.namelist()==original.namelist()
    assert all(original.getinfo(n).CRC==pack.getinfo(n).CRC for n in pack.namelist())
    for g in ["NAMED","NAMED_SHARED"]:
        with ZipFile(folder/(g+".xlsx")) as z:
            assert z.namelist()==pack.namelist() and z.testzip() is None
            assert {n for n in pack.namelist() if z.getinfo(n).CRC!=pack.getinfo(n).CRC} == parts|{"xl/workbook.xml"}
            wb=z.read("xl/workbook.xml")
            assert re.sub(rb'<definedName name="_xlfix_ref_b[c]?">[^<>]*</definedName>',b'',wb)==pack.read("xl/workbook.xml")
            # Ensure all other cell markup, especially cached results, remains unchanged.
            for n in parts:
                def digest(archive):
                    h=hashlib.sha256()
                    with archive.open(n) as source:
                        carry=b''
                        while data:=source.read(2<<20):
                            block=carry+data
                            cut=block.rfind(b'</row>')+6
                            assert cut>5 or len(data)<2<<20
                            if cut<=5:
                                carry=block
                                continue
                            h.update(re.sub(rb'<f(?: [^>]*)?(?<!/)>[^<]*</f>|<f(?: [^>]*)?/>',b'',block[:cut]))
                            carry=block[cut:]
                        h.update(carry)
                    return h.digest()
                assert digest(z)==digest(pack)

def read(name):
    with (root/(name+'.csv')).open(encoding='utf-8-sig') as f:
        return list(csv.DictReader(f))

def check_values(name):
    rows=read(name)
    for g in {r["group"] for r in rows}:
        for stage in {r["stage"] for r in rows}:
            subset=[r for r in rows if r['group']==g and r['stage']==stage]
            assert {int(r['sheet']) for r in subset} == {1,6,8,9,10,15}
            print(g,stage,sum(int(r['checked']) for r in subset),sum(int(r['different']) for r in subset))

for name,key,field in [('name-open','group','open_ms'),('summary','group','full_ms'),('columns','col','ms')]:
    rows=read(name)
    for k in sorted({r[key] for r in rows}):
        times=[float(r[field]) for r in rows if r[key]==k]
        assert len(times)==3
        print(k,median(times))
check_values("name-values")
check_values("roundtrip-values")
