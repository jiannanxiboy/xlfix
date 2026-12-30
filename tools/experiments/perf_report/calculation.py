"""Stage pinned lab copies, or publish anonymous Excel measurements. No Excel in product code."""
import argparse
from collections import Counter
import csv
from io import StringIO
import json
import re
import struct
from zipfile import ZipFile

from build import LAB, ROOT, put
from measure import sha, stable
from package import files, PRIVATE

WORK = LAB / 'recalc'


def check_fixture(path, sheets):
    """Extra checks for the repository's already tested fixtures, not an arbitrary file opener."""
    if path.suffix == '.xls':
        import olefile
        with olefile.OleFileIO(str(path)) as ole:
            assert not any('VBA' in '/'.join(x).upper() for x in ole.listdir())
            data = ole.openstream('Workbook').read()
        pos = count = 0
        while pos+4 <= len(data):
            code, size = struct.unpack_from('<HH', data, pos)
            if code == 0x85:
                assert data[pos+9] == 0  # worksheet, no macro sheets
                count += 1
            pos += size+4
            if code == 10:
                break
        assert count == sheets
        return
    with ZipFile(path) as z:
        for part in z.namelist():
            assert not re.search(r'vbaProject|macrosheets|dialogsheets', part, re.I)
            if re.search(r'connections|querytable|pivotcachedefinition',part,re.I):
                assert not re.search(rb'(?i)refreshOn(?:Load|Open|FileOpen)\s*=\s*"(?:1|true)"',z.read(part))
            if re.search(r'externalLink\d+\.xml$',part):
                assert b'ddeLink' not in z.read(part)
        assert not re.search(rb'(?i)auto_open|excel4|EXEC\(|WEBSERVICE\(|REGISTER\(',z.read('xl/workbook.xml'))


# Laboratory samples only, deliberately outside verdict.js. Paired examples include
# the most frequent lookup and aggregate columns AND comparison cells / regions.
# These coordinates are never read by the inspector or by the risk rules.
TOUCH = {
    7:  [(17,'B6'), (35,'A6'), (10,'C12'), (17,'C1')],
    8:  [(12,'C12'), (17,'C3'), (12,'H6')],
    10: [(6,'A3'), (7,'B3'), (6,'B3')],
    11: [(37,'D4'), (37,'B4'), (12,'C26'), (37,'E4')],
    13: [(10,'K3'), (15,'L3'), (14,'K3'), (1,'C6'), (10,'B3')],
    14: [(12,'C12'), (17,'C3'), (12,'H6')],
    15: [(2,'B6'), (4,'H8'), (2,'B4')],
}
AREA = {
    7:  [(17,'AN6:AN105'), (17,'D6:D105'), (16,'R7:R106'), (24,'M9:M108'), (9,'B7:B106'), (11,'H2:H101')],
    8:  [(12,'X12:X111'), (12,'Y12:Y111'), (15,'E2:E101'), (6,'H5444:H5543')],
    10: [(6,'I3:I102'), (6,'G57:G156'), (4,'AP7:AP106')],
    11: [(37,'AE4:AE103'), (37,'I4:I103'), (37,'BF4:BF103'), (37,'AV4:AV103'),
         (12,'AN26:AN125'), (5,'D2:D101')],
    13: [(1,'H6:H105'), (1,'N6:N105'), (1,'E6:E105'), (10,'A3:A102'), (15,'R2:R101'),
         (1,'H6:H342'), (10,'A3:A339')],
    14: [(12,'X12:X111'), (12,'Y12:Y111'), (15,'E2:E101'), (6,'H5444:H5543')],
    15: [(2,'AA1345:AA1444'), (4,'R8:R107'), (4,'AA199:AA298')],
}


def stage_probes(cases):
    for kind, tests in [('touch', TOUCH), ('area', AREA)]:
        batch = []
        for case in cases:
            if case['side']!='output' or case['id'] not in tests:
                continue
            probes=[dict(index=j, addr=a) for j,a in tests[case['id']]]
            batch.append({**case, 'probes':probes})
        assert len(batch)==len(tests)
        put(WORK/(kind+'.json'),stable(batch))


def stage_controls():
    """Cache *generated* control data for automatic calculation in the same Excel build.
    Never edits an input, output or the source stress fixtures. The control path is
    separate and only accepts shapes built by cases.py + controls.py.
    """
    from controls import FIXTURES, POPULATED, PROBES
    from io import BytesIO
    from zipfile import ZIP_DEFLATED
    meta = POPULATED | PROBES
    batch = []
    for name in ('fixed-small-data', 'fixed-mid-data', 'fixed-large-data', 'index', 'rows', 'sum'):
        i = FIXTURES.index(name)+101
        rows, limit = meta[name]
        source = LAB/'cases'/(name+'.xlsx')
        check_fixture(source, 4)
        output = BytesIO()
        # Values are the deterministic integers in cases.py. Check all 10
        # columns and calculate their exact numeric caches without Excel.
        with ZipFile(source) as src, ZipFile(output,'w',compression=ZIP_DEFLATED,compresslevel=4) as out:
            sheet = src.read('xl/worksheets/sheet3.xml')
            assert len(re.findall(rb'<v>\d+</v>',sheet))==500000
            values = [int(x) for x in re.findall(rb'<v>(\d+)</v>',sheet)[:limit*10]]
            expected = {}
            for j,c in enumerate(b'ABCDEFGHIJ'):
                a=values[j::10]
                op={'index':'INDEX','rows':'ROWS','sum':'SUM'}.get(name,'MAX')
                result={'INDEX':a[0],'ROWS':len(a),'SUM':sum(a),'MAX':max(a)}[op]
                expr=f"{op}(Data!${chr(c)}$1:{chr(c)}{limit}{',1' if op=='INDEX' else ''})"
                expected[expr.encode()] = str(result).encode()
            for part in src.namelist():
                raw = src.read(part)
                if part == 'xl/workbook.xml':
                    # Matches Application.CalculationVersion in the archived
                    # control/modes.csv. Verifiable at run time in calculation.ps1.
                    raw, count=re.subn(rb'<calcPr [^>]+/>',b'<calcPr calcId="191029" fullCalcOnLoad="0"/>',raw)
                    assert count==1
                elif part == 'xl/worksheets/sheet1.xml':
                    raw,count=re.subn(rb'<f>([^<]+)</f><v>1</v>',
                                     lambda m:b'<f>'+m[1]+b'</f><v>'+expected[m[1]]+b'</v>',raw)
                    assert count==rows*10
                out.writestr(part,raw)
        path = WORK/'copies'/'control'/f'workbook{i}.xlsx'
        put(path,output.getvalue())
        # A1 is read by all formulas in a column. A1 on the independent
        # (non-source) sheet is not used. No input value leaves the process.
        probes=[dict(index=3,addr='A1'), dict(index=2,addr='A1')]
        batch.append(dict(id=i,side='control',sha=sha(output.getvalue()),file=path.name,
                          name=name,sheets=4,probes=probes))
        print(i,name,'formulas',rows*10,'cells per range',limit)
    put(WORK/'control.json',stable(batch))
    concentrate()


def concentrate():
    """Same 125,000 MAX formulas and 20,000-row inputs. Only change fan-out."""
    from io import BytesIO
    from zipfile import ZIP_DEFLATED
    path=WORK/'control.json'
    cases=json.loads(path.read_bytes())
    base=next(c for c in cases if c['name']=='fixed-mid-data')
    srcpath=WORK/'copies'/'control'/base['file']
    assert base['side']=='control' and sha(srcpath.read_bytes())==base['sha']
    output=BytesIO()
    with ZipFile(srcpath) as src, ZipFile(output,'w',compression=ZIP_DEFLATED,compresslevel=4) as out:
        for part in src.namelist():
            data=src.read(part)
            if part=='xl/worksheets/sheet1.xml':
                pattern=rb'<f>MAX\(Data!\$([A-J])\$1:\1(?:20000)\)</f><v>\d+</v>'
                key=re.search(pattern,data)
                assert key and key[1]==b'A'
                data,count=re.subn(pattern,key[0],data)
                assert count==125000
            out.writestr(src.getinfo(part),data)
    new=WORK/'copies'/'control'/'workbook121.xlsx'
    put(new,output.getvalue())
    item={**base,'id':121,'file':new.name,'sha':sha(output.getvalue()),'name':'single-input'}
    put(path,stable([x for x in cases if x['id']!=121]+[item]))


def stage_searches():
    """Matched local exact lookups: change key membership or the lookup extent alone."""
    import xlsxwriter
    from io import BytesIO
    from zipfile import ZIP_DEFLATED
    batch=[]
    for i,name in enumerate(('search-hits','search-misses','search-bounded'),122):
        target=WORK/'copies'/'search'/f'workbook{i}.xlsx'
        editable=BytesIO()
        wb=xlsxwriter.Workbook(editable,{'in_memory':True})
        result,other,data,unused=[wb.add_worksheet(n) for n in ('Result','Other','Data','Unused')]
        other.write_string(0,0,'control')
        unused.write_number(0,0,1)
        for j in range(64):
            data.write_string(j,0,f'key{j:04}')
            data.write_number(j,1,j+1)
        search,ret=('A1:A64','B1:B64') if name=='search-bounded' else ('A:A','B:B')
        for j in range(1024):
            key=j%64 if name=='search-hits' else 1000+j
            result.write_string(j,0,f'key{key:04}')
            result.write_formula(j,1,f'=_xlfn.XLOOKUP(A{j+1},Data!{search},Data!{ret},0)',None,
                                 key+1 if name=='search-hits' else 0)
        wb.close()
        buf=BytesIO()
        with ZipFile(editable) as src, ZipFile(buf,'w',compression=ZIP_DEFLATED) as out:
            for part in src.namelist():
                value=src.read(part)
                if part=='xl/workbook.xml':
                    value,n=re.subn(rb'<calcPr [^>]+/>',b'<calcPr calcId="191029" fullCalcOnLoad="0"/>',value)
                    assert n==1
                out.writestr(src.getinfo(part),value)
        put(target,buf.getvalue())
        check_fixture(target,4)
        batch.append(dict(id=i,side='search',file=target.name,name=name,sha=sha(buf.getvalue()),sheets=4,
                          probes=[dict(index=3,addr='A1'),dict(index=2,addr='A1')]))
    put(WORK/'search.json',stable(batch))


def stage_cached():
    """Only generated fixtures may be primed by Excel. Keep the source pins."""
    originals=json.loads((WORK/'control.json').read_bytes())
    ready=[]
    with (WORK/'prime.csv').open(encoding='utf-8-sig') as handle:
        for row in csv.DictReader(handle):
            case=next(c for c in originals if row['sha']==c['sha'])
            assert row['state']=='0' and row['read_only']=='True' and case['side']=='control'
            path=WORK/'copies'/'cached'/case['file']
            check_fixture(path,case['sheets'])
            assert sha(path.read_bytes())==row['saved_sha']
            ready.append({**case,'side':'cached','sha':row['saved_sha']})
    put(WORK/'cached.json',stable(sorted(ready,key=lambda c:c['id'])))
    print(len(ready),'primed controls')


def stage_contrasts():
    """Alter one opening signal on fresh copies of Excel-saved synthetic controls."""
    from io import BytesIO
    from zipfile import ZIP_DEFLATED
    batch=[]
    for c in json.loads((WORK/'cached.json').read_bytes()):
        if c['name'] not in ('fixed-small-data','fixed-mid-data','index'):
            continue
        source=WORK/'copies'/'cached'/c['file']
        assert sha(source.read_bytes())==c['sha']
        arms=('always',) if c['name']=='fixed-small-data' else ('nochain','forced')
        for arm in arms:
            output=BytesIO()
            with ZipFile(source) as src, ZipFile(output,'w',compression=ZIP_DEFLATED,compresslevel=4) as out:
                assert 'xl/calcChain.xml' in src.namelist()
                for part in src.namelist():
                    raw=src.read(part)
                    if arm=='nochain':
                        if part=='xl/calcChain.xml':
                            continue
                        if part in ('[Content_Types].xml','xl/_rels/workbook.xml.rels'):
                            raw,count=re.subn(rb'<[^<>]+calcChain[^<>]+/>',b'',raw)
                            assert count==1
                    elif part=='xl/workbook.xml':
                        flag=b'forceFullCalc' if arm=='always' else b'fullCalcOnLoad'
                        assert flag+b'=' not in raw
                        raw,count=re.subn(rb'<calcPr ',b'<calcPr '+flag+b'="1" ',raw)
                        assert count==1
                    out.writestr(src.getinfo(part),raw)
            dst=WORK/'copies'/arm/c['file']
            put(dst,output.getvalue())
            with ZipFile(dst) as altered, ZipFile(source) as src:
                same=[p for p in src.namelist() if p.startswith('xl/worksheets/')]
                assert len(same)==4 and all(src.read(p)==altered.read(p) for p in same)
            batch.append({**c,'side':arm,'sha':sha(output.getvalue())})
    assert len(batch)==5
    # A forced workbook may report pending again as soon as it returns.
    # Inspect its state separately. No time from this arm is published.
    put(WORK/'setting.json',stable([c for c in batch if c['side']=='always']))
    put(WORK/'contrast.json',stable([c for c in batch if c['side']!='always']))


def stage():
    cases = {}
    for i, side, ms, p, digest in sorted(files(), key=lambda x: x[1]!='output'):
        # No attempt to recover/open a known damaged input. Identical copies share trials.
        if ms is None or digest in cases:
            continue
        source = json.loads((PRIVATE / (digest+'.json')).read_bytes())['report']
        count = source['metrics']['sheets']
        check_fixture(p, count)
        case = dict(id=i, side=side, sha=digest, file=p.name, sheets=count, probes=[])
        path = WORK/'copies'/side/p.name
        if not path.is_file():
            put(path, p.read_bytes())
        assert sha(path.read_bytes()) == digest
        cases[digest] = case
    put(WORK/'full.json',stable(list(cases.values())))
    stage_probes(cases.values())
    # Diffuse lookup and aggregation evidence: check all substantial formula
    # sheets in a separate validation pass, without timing a GUI or a redraw.
    candidate=next(c for c in cases.values() if c['id']==7 and c['side']=='output')
    source=json.loads((PRIVATE/(candidate['sha']+'.json')).read_bytes())['report']
    probes=[dict(index=s['index'],addr='sheet') for s in source['profile']['sheets'] if s['formulas']>=100]
    put(WORK/'sheet.json',stable([{**candidate,'probes':probes}]))
    # Follow-up after comparing sheets: probe five inputs and six result
    # columns of the slowest isolated sheet, including negative controls.
    checks=[(26,'C10'),(42,'A3'),(9,'A7'),(10,'E8'),(24,'C9')]
    checks+=[(23,f'{c}5:{c}104') for c in ('D','U','V','Y','AG','AJ')]
    probes=[dict(index=j,addr=a) for j,a in checks]
    put(WORK/'focus.json',stable([{**candidate,'probes':probes}]))
    # Same coordinates, same isolated Excel protocol. Only include
    # workbooks previously observed to use automatic calculation.
    automatic=[]
    for case in json.loads((WORK/'touch.json').read_bytes()):
        if case['id'] not in (7,8,10,11,14,15):
            continue
        if case['id']==candidate['id']:
            case['probes'] += [p for p in probes if ':' not in p['addr']]
        automatic.append(case)
    assert len(automatic)==6 and sum(len(c['probes']) for c in automatic)==25
    put(WORK/'automatic.json',stable(automatic))
    print(len(cases),'unique, previously openable artifacts')


PUBLIC = ROOT/'docs/research/performance-calculation-times.csv'
COLUMNS = """study sample side sha256 round utc version mode quiet exclude open_ms full_ms idle_ms
    sheet address count write_ms pending calc_ms undo_ms restore_ms""".split()


def publish():
    """Keep rejected windows in the audit file; only complete quiet repeats enter the page."""
    records = []
    for study in ('full','touch','automatic','area','sheet','focus','cached','contrast','search'):
        cases=json.loads((WORK/(study+'.json')).read_bytes())
        if study=='cached':
            assert len(cases)==len(json.loads((WORK/'control.json').read_bytes()))
        pending={(c['sha'],r) for c in cases for r in range(1,4)}
        for suffix in ('','-overlap','-busy'):
            path=WORK/(study+suffix+'.csv')
            if not path.exists():
                continue
            with path.open(encoding='utf-8-sig') as handle:
                for row in csv.DictReader(handle):
                    ok=not suffix
                    assert (row['quiet']=='True')==(suffix!='-overlap')
                    assert row['read_only']=='True' and row['state']=='0'
                    key=(row['sha'],int(row['round']))
                    case=next(c for c in cases if c['sha']==key[0])
                    assert int(row['sample'])==case['id'] and row['side']==case['side']
                    assert int(row['sheets'])==case['sheets']
                    path=WORK/'copies'/case['side']/case['file']
                    assert sha(path.read_bytes())==case['sha']
                    if ok:
                        pending.remove(key)
                        if study=='automatic':
                            assert row['mode']=='-4105'
                    probes=json.loads(row.get('results') or '[]')
                    assert sorted((p['sheet'],p['address']) for p in probes)==sorted(
                        (p['index'],p['addr']) for p in case['probes'])
                    for detail in (probes or [{}]):
                        item=dict(row,**detail,study=study,sha256=key[0],quiet=int(ok),exclude=suffix.lstrip('-'))
                        if study in ('cached','contrast','search'):
                            item['sample']=case['name']
                        records.append({k:item.get(k,'') for k in COLUMNS})
        if pending:
            raise ValueError(f'{study}: {len(pending)} missing repeats')
    buf=StringIO()
    out=csv.DictWriter(buf,fieldnames=COLUMNS,lineterminator='\n')
    out.writeheader()
    out.writerows(records)
    put(PUBLIC,buf.getvalue().encode())
    print('published',Counter((r['study'],r['quiet']) for r in records))


if __name__=='__main__':
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--controls',action='store_true')
    parser.add_argument('--cached',action='store_true')
    parser.add_argument('--search',action='store_true')
    parser.add_argument('--contrast',action='store_true')
    parser.add_argument('--publish',action='store_true')
    args=parser.parse_args()
    if args.publish:
        publish()
    elif args.contrast:
        stage_contrasts()
    elif args.search:
        stage_searches()
    elif args.cached:
        stage_cached()
    elif args.controls:
        stage_controls()
    else:
        stage()
