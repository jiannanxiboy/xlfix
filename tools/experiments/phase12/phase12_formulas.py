"""Controlled changes to the actual SUMIFS formulas of sample 13, development only."""
import os
from pathlib import Path
from zipfile import ZipFile, ZIP_DEFLATED
import re
import xml.etree.ElementTree as ET

RUNS = Path(os.environ.get("XLFIX_RUNS") or ".local/runs")

root = RUNS / "phase12"
folder=root/"probes"
folder.mkdir(parents=True,exist_ok=True)
part="xl/worksheets/sheet1.xml"
with ZipFile(RUNS / "phase11/probes/PACK.xlsx") as src:
    names=[s.get("name") for s in ET.fromstring(src.read("xl/workbook.xml")).find("{*}sheets")]
    limits={}
    for idx in (6,8,9,10,14,15):
        with src.open(f'xl/worksheets/sheet{idx}.xml') as f:
            limits[names[idx-1]]=int(re.search(rb'<dimension ref="A1:[A-Z]+(\d+)"',f.read(4096))[1])
    original=src.read(part).decode("utf8")
    def change(match):
        args=match[1].split(',')
        assert len(args)==5
        if mode=='SWAP':
            args=args[:1]+args[3:]+args[1:3]
        else:
            for i in [0,1,3]:
                m=re.fullmatch(r"([^!]+)!(\$[A-Z]+):\2",args[i])
                assert m and m[1].strip("'") in limits
                n=limits[m[1].strip("'")]
                args[i]="%s!%s$1:%s$%d"%(m[1],m[2],m[2],n)
        return "SUMIFS("+",".join(args)+")"
    for mode in ('SWAP','BOUND'):
        data,n=re.subn(r'SUMIFS\(([^()]*)\)',change,original)
        assert n==26618
        raw=data.encode("utf8")
        rx=rb'<f>[^<]*SUMIFS\([^<]*</f>'
        a,ca=re.subn(rx,b'',raw)
        b,cb=re.subn(rx,b'',original.encode('utf8'))
        assert a==b and ca==cb==10108
        path=folder/(mode+".xlsx")
        with ZipFile(path,'x',ZIP_DEFLATED,compresslevel=1) as out:
            for k in src.namelist():
                out.writestr(k,raw if k==part else src.read(k))
        with ZipFile(path) as z:
            assert [k for k in z.namelist() if z.getinfo(k).CRC != src.getinfo(k).CRC]==[part]
        print(mode,n,path.stat().st_size,flush=True)
