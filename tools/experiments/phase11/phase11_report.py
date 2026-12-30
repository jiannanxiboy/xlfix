"""Validate the phase 11 contrasts, keeping business data out of the report."""
import os
import csv
import hashlib
from pathlib import Path
import re
from statistics import median
from zipfile import ZipFile

RUNS = Path(os.environ.get("XLFIX_RUNS") or ".local/runs")

p = RUNS / "phase11"
probes = p / 'probes'


def read(name):
    with (p / (name+'.csv')).open(encoding='utf-8-sig') as f:
        return list(csv.DictReader(f))


def totals(records, key):
    return sum(int(x[key]) for x in records)


sheets = read('sheets')
assert len(sheets) == 16 and all(r['chain']==r['formulas'] for r in sheets)
assert totals(sheets,'error_cells') == totals(read('errors'),'count')
formula_errors = sum(int(x['count']) for x in read('errors') if x['type']!='constant')
calcs = read('calc-BASE')
assert len(calcs)==9 and all(int(x['errors']) == formula_errors for x in calcs)
assert len(read('ranges')) == 3 * sum(int(x['formulas'])>0 for x in sheets)
assert hashlib.sha256(Path('sample/workbook13.xlsx').read_bytes()).hexdigest() == os.environ["XLFIX_WORKBOOK13_SHA256"]
opens = read('open')
assert len(opens)==21 and all(x['mode']=='-4135' and x['state']=='0' for x in opens)
chain = {'xl/calcChain.xml','xl/_rels/workbook.xml.rels','[Content_Types].xml'}
with ZipFile(probes/'PACK.xlsx') as pack, (p/'contrast.csv').open('w',newline='') as f:
    w = csv.writer(f,lineterminator='\n')
    w.writerow(['group','package_bytes','open_ms_median','open_ms_min','open_ms_max'])
    others = [k for k in pack.namelist() if not re.fullmatch(r'xl/worksheets/sheet\d+\.xml',k)]
    for g in ['BASE','PACK','NAMES','CHAIN','CACHE','PLAIN','REST','EMPTY']:
        path = probes/(g+'.xlsx')
        with ZipFile(path) as z:
            skip = {'xl/styles.xml'} if g=='NAMES' else chain if g not in ('BASE','PACK') else set()
            assert set(pack.namelist())-set(z.namelist()) == ({'xl/calcChain.xml'} if skip==chain else set())
            for n in (others if g in ['CACHE','PLAIN','REST','EMPTY'] else pack.namelist()):
                if n not in skip:
                    assert z.getinfo(n).CRC == pack.getinfo(n).CRC
        if g == 'BASE':
            times = [int(t['ms']) for t in calcs if t['phase']=='open']
        else:
            runs = [t for t in opens if t['group']==g]
            times = [int(t['open_ms']) for t in runs]
            rows = [t for t in sheets if not (g=='REST' and t['sheet'] in ('10','15'))]
            assert int(runs[0]['nonempty'])==(0 if g=='EMPTY' else totals(rows,'values'))
        assert len(times)==3
        w.writerow([g,path.stat().st_size,median(times),min(times),max(times)])
    with ZipFile(probes/'ONE.xlsx') as one:
        part='xl/worksheets/sheet6.xml'
        assert [k for k in pack.namelist() if one.getinfo(k).CRC != pack.getinfo(k).CRC]==[part]
        before, after = pack.read(part),one.read(part)
        assert after.count(b'<f t="shared"')==64
        formula = re.compile(rb'<f(?: [^>]*)?(?<!/)>[^<]*</f>|<f(?: [^>]*)?/>')
        assert formula.sub(b'',after) == formula.sub(b'',before)
print("OK")
