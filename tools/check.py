"""Independent sample verification. Requires olefile and xlrd for BIFF."""
import sys, re, struct, zipfile, olefile, xlrd
from pathlib import Path
from check_blanks import check_sheet

def records(path):
    data = olefile.OleFileIO(str(path)).openstream("Workbook").read()
    i = sheet = 0
    while i + 4 <= len(data):
        kind, size = struct.unpack_from("<HH", data, i)
        value = data[i+4:i+4+size]
        i += 4+size
        if kind == 10:
            sheet += 1
        yield sheet, kind, value
        if sheet == 14 and path.stem == "workbook5":
            break

def cells(path):
    return sorted((s,k,v[:4]+v[6:]) for s,k,v in records(path) if k in (6,515))

def check_xls(a,b):
    if a.stem == "workbook5":
        assert cells(a)==cells(b) and len(cells(b))==16120
        assert [v[4:] for _,k,v in records(a) if k==133]==[v[4:] for _,k,v in records(b) if k==133]
    else:
        assert [(s,k,v) for s,k,v in records(a) if k not in (252,60)]==[(s,k,v) for s,k,v in records(b) if k not in (252,60)]
        x,y=[xlrd.open_workbook(str(p),on_demand=True,formatting_info=True) for p in (a,b)]
        assert x._sharedstrings==y._sharedstrings
        for i,runs in x._rich_text_runlist_map.items():
            fixed=y._rich_text_runlist_map[i]
            assert all(l[0]<r[0] for l,r in zip(fixed,fixed[1:]))
            assert set(runs)<=set(fixed)

def check_xlsx(a,b):
    x,y=zipfile.ZipFile(a),zipfile.ZipFile(b)
    assert set(x.namelist())==set(y.namelist()) and y.testzip() is None
    expected = {"workbook15": {5, 12}, "workbook8": {8, 13}, "workbook14": {8, 13}}.get(a.stem, set())
    if expected or a.stem in ("workbook8","workbook14"):
        assert x.read("xl/styles.xml") == y.read("xl/styles.xml")
    for f in x.namelist():
        if x.getinfo(f).CRC==y.getinfo(f).CRC:
            continue
        if f.startswith("xl/worksheets/sheet"):
            index = int(f.split("/sheet")[-1].split(".")[0])
            if index in expected:
                expected.remove(index)
                with x.open(f) as src, y.open(f) as dst:
                    check_sheet(src, dst, index)
                continue
            assert a.stem not in ("workbook8","workbook14","workbook15"), f
            old=x.read(f)
            old=old.replace(b'<f>=',b'<f>').replace(b'copies="0"',b'copies="1"').replace(b'<controls><control r:id="rId3"/></controls>',b'')
            assert old==y.read(f),f
        else:
            assert f in ('[Content_Types].xml','xl/workbook.xml','xl/styles.xml') or f.startswith("xl/externalLinks/"),f
    assert not expected, (a, "missing blank-styles changes", expected)

for src in sorted(Path("sample").iterdir()):
    if not src.is_file() or src.name.startswith("~$") or src.suffix.lower() not in (".xls", ".xlsx"):
        continue
    output=Path(sys.argv[1] if len(sys.argv)>1 else "repaired")/src.name
    (check_xls if src.suffix.lower()==".xls" else check_xlsx)(src,output)
    print(src.name,"OK")

