"""Sample 13 only. Introduce two workbook names in disposable test packages."""
import os
from pathlib import Path
from zipfile import ZipFile, ZIP_DEFLATED
import csv
import re

RUNS = Path(os.environ.get("XLFIX_RUNS") or ".local/runs")

src = RUNS / "phase11/probes"
root = RUNS / "phase12"
targets=(6,8,9,10,15)
with ZipFile(src/"PACK.xlsx") as f:
    head=f.open("xl/worksheets/sheet6.xml").read(20000)
    ext=re.search(rb'<f>VLOOKUP\(D3,(\[3\][^!]*!)\$B:\$C,2,0\)</f>',head)[1]
defs={ext+b'$B:$C':b'_xlfix_ref_bc',ext+b'$B:$B':b'_xlfix_ref_b'}
def patch(data):
    result=bytearray()
    pos=n=0
    for m in re.finditer(rb'<f(?: t="shared" ref="[^"]+" si="\d+")?>VLOOKUP\([A-Z]+\d+,(\[3\][^!<>]*!\$B:\$[BC]),[12],0\)</f>',data):
        result.extend(data[pos:m.start(1)])
        result.extend(defs[m[1]])
        pos=m.end(1)
        n+=1
    result.extend(data[pos:])
    back=result
    for key,val in defs.items():
        back=back.replace(val,key)
    assert back == data
    return result,n

with (root/"named.csv").open("w",newline="") as f:
    w=csv.writer(f,lineterminator='\n')
    w.writerow(["group","sheet","changed_expressions","original_bytes","new_bytes"])
    for mode,original in (("NAMED_SHARED","ORDERED"),("NAMED","PACK")):
        path=root/"probes"/(mode+".xlsx")
        with ZipFile(src/(original+'.xlsx')) as z, ZipFile(path,'x',ZIP_DEFLATED,compresslevel=1) as dst:
            for name in z.namelist():
                data=z.read(name)
                if name=="xl/workbook.xml":
                    assert all(v not in data for v in defs.values())
                    add=b''.join(b'<definedName name="'+v+b'">'+k+b'</definedName>' for k,v in defs.items())
                    data=data.replace(b'</definedNames>',add+b'</definedNames>')
                    assert data.count(add)==1
                if (m:=re.fullmatch(r'xl/worksheets/sheet(\d+)\.xml',name)) and int(m[1]) in targets:
                    size=len(data)
                    data,n=patch(data)
                    w.writerow([mode,m[1],n,size,len(data)])
                    f.flush()
                dst.writestr(name,data)
                del data
        print(mode,path.stat().st_size,flush=True)
