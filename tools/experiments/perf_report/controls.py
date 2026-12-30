"""Stage offline stress-test fixtures. Never open Excel or process a user workbook here."""
import argparse
import csv
from collections import defaultdict
from io import BytesIO
import json
import re
from statistics import median
from zipfile import ZIP_DEFLATED, ZipFile

from build import LAB, ROOT, put
from cases import CASES, N
from measure import run

CONTROL = LAB / 'control'
FIXED = {'fixed-small': (5000,10000), 'fixed-mid': (12500,20000), 'fixed-large': (N,N)}
POPULATED = {k+'-data': v for k,v in FIXED.items()}
PROBES = {k: FIXED['fixed-mid'] for k in ('right','below','local')}
PROBES.update({k: FIXED['fixed-large'] for k in ('index','rows')})
PROBES.update({'sum': FIXED['fixed-mid'], 'average': FIXED['fixed-large']})
FIXTURES = ('values', 'ledger', 'simple', 'running', 'mixed', 'varied', 'outlier',
            *FIXED, *POPULATED, *PROBES)
MAX_RANGE = re.compile(rb'MAX\(Data!\$([A-J])\$1:\1(\d+)\)')


def ranges(rows=N, limit=None, populated=False, probe=''):
    """Pin all ranges to a fixed endpoint, or preserve only one maximum at A50000."""

    def replace(m):
        c, r = m.groups()
        if limit is not None:
            if probe=='right':
                c=bytes([ord(c)+10])
            first=N+1 if probe=='below' else 1
            ref=(b'' if probe=='local' else b'Data!')+b'$'+c+b'$'+str(first).encode()
            ref+=b':'+c+str(first+limit-1).encode()
            if probe=='index':
                return b'INDEX('+ref+b',1)'
            op=probe.upper().encode() if probe in ('rows','sum','average') else b'MAX'
            return op+b'('+ref+b')'
        if c == b'A' and r == str(N).encode():
            return m[0]
        # Equal-length XML makes even the original byte and offset counters identical.
        return b'MAX('+b' '*(len(r)-1)+b'Data!$'+c+b'$1:'+c+b'1)'

    target = BytesIO()
    if populated:
        with ZipFile(CASES/'values.xlsx') as src:
            values=src.read('xl/worksheets/sheet1.xml')
    with ZipFile(CASES/'running.xlsx') as src, ZipFile(target,'w',compression=ZIP_DEFLATED,compresslevel=4) as out:
        for part in src.namelist():
            xml = src.read(part)
            if part == 'xl/worksheets/sheet1.xml':
                if rows < N:
                    xml = xml[:xml.index(f'<row r="{rows+1}">'.encode())] + xml[xml.index(b'</sheetData>'):]
                    xml = xml.replace(f'A1:J{N}'.encode(),f'A1:J{rows}'.encode())
                changed, n = MAX_RANGE.subn(replace,xml)
                assert n == 10*rows and (limit is not None or len(changed) == len(xml))
                xml = changed
                if probe=='local':
                    # Put the same formulas in K:T beside A:J values.
                    moved=re.sub(rb'<c r="([A-J])',lambda m:b'<c r="'+bytes([ord(m[1])+10]),xml)
                    blocks=iter(re.findall(rb'<row r="\d+">(.*?)</row>',moved))
                    xml,n=re.subn(b'</row>',lambda _: next(blocks)+b'</row>',values,count=rows)
                    assert n==rows
                    xml=xml.replace(b'A1:J50000',b'A1:T50000')
            if part=='xl/worksheets/sheet3.xml' and populated and probe!='local':
                xml = values
            out.writestr(part,xml)
    return target.getvalue()


def prepare():
    # Only the local, macro-free, four-sheet test shapes in cases.py.
    put(CASES/'outlier.xlsx', ranges())
    extra=FIXED|POPULATED|PROBES
    for k, args in extra.items():
        put(CASES/f'{k}.xlsx', ranges(*args,populated=k not in FIXED,probe=k if k in PROBES else ''))
    expected = {'[Content_Types].xml','_rels/.rels','xl/_rels/workbook.xml.rels',
                'xl/workbook.xml','xl/styles.xml','xl/theme/theme1.xml','docProps/core.xml',
                'docProps/app.xml',*(f'xl/worksheets/sheet{i}.xml' for i in range(1,5))}
    for n, k in enumerate(FIXTURES,101):
        p = CASES/f'{k}.xlsx'
        with ZipFile(p) as z:
            assert set(z.namelist()) == expected and len(z.namelist()) == len(expected)
            assert not any(b'External' in z.read(x) for x in z.namelist() if x.endswith('.rels'))
            cells=10*extra.get(k,(N,))[0]+(10*N if k=='local' else 0)
            assert z.read('xl/worksheets/sheet1.xml').count(b'<c ') == cells
        put(CONTROL/'inputs'/f'workbook{n}.xlsx',p.read_bytes())
        print(n,k)
    # Reuse the repository's read-only benchmark with the corresponding sheet counts.
    # It refuses to touch pre-existing Excel processes and never saves the file.
    script = (ROOT/'tools/experiments/open_cost/measure.ps1').read_text('utf-8-sig')
    key = '$sheets = @{8=18; 11=48; 13=16; 14=18; 15=12}'
    assert script.count(key) == 1
    counts = ';'.join(f'{i}=4' for i,_ in enumerate(FIXTURES,101))
    put(CONTROL/'measure.ps1',script.replace(key,'$sheets = @{'+counts+'}').encode())
    check_pair()
    for k,(rows,limit) in extra.items():
        data,_ = run(CASES/f'{k}.xlsx','client','trial',None)
        sheets = data['report']['profile']['sheets']
        s = sheets[0]
        assert s['coverage']=='full' and s['large_areas']==s['formulas']==rows*10
        assert s['refs']['largest'][0]['size']==limit
        assert s['refs']['large_bounds']==10
        assert sheets[2]['content']==(1 if k in FIXED or k=='local' else 10*N)
        assert s['refs']['other']==(0 if k=='local' else rows*10)


def check_pair():
    views = []
    for k, count in [('running',10*(N-9999)), ('outlier',1)]:
        data,_ = run(CASES/f'{k}.xlsx','client','trial',None)
        p = data['report']['profile']
        assert all(s['coverage']=='full' for s in p['sheets'])
        assert sum(s.pop('large_areas') for s in p['sheets'])==count
        assert sum(s['refs'].pop('large_bounds') for s in p['sheets'])==min(count,1024)
        views.append(p)
    assert views[0]==views[1], 'old summaries should be indistinguishable'
    print('Identical original profiles. Distinct counts for large formulas and coordinates.')


def timings():
    result=defaultdict(list)
    for name in ('controls','modes','edge','probes'):
        log=CONTROL/f'{name}.csv'
        if not log.exists():
            continue
        with log.open(encoding='utf-8-sig') as file:
            for r in csv.DictReader(file):
                assert r['read_only']=='True' and r['sheets']=='4'
                assert r['group'] in ('BASE','AUTO','MANUAL')
                if r['group']=='MANUAL':
                    assert r['mode']=='-4135'
                else:
                    assert r['mode']=='-4105' and r['state']=='0'
                k=FIXTURES[int(r['sample'])-101]
                p=CONTROL/'inputs'/f"workbook{r['sample']}.xlsx"
                assert p.stat().st_size==int(r['bytes'])
                result[k+' '+r['group']].append(float(r['open_ms']))
    assert result, 'no control experiment log'
    print(json.dumps({k:[median(v),v] for k,v in result.items()},indent=2))


if __name__=='__main__':
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--times', action='store_true', help='read a completed control experiment')
    if parser.parse_args().times:
        timings()
    else:
        prepare()
