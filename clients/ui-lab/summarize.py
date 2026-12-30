"""Report only complete, paired measurements. Run from the lab or another folder."""
import csv
import hashlib
import math
from pathlib import Path
from statistics import median
from zipfile import ZIP_DEFLATED, ZipFile

root = Path(__file__).resolve().parent
out, target = root/'results', root/'target'
build = list(csv.DictReader((out/'build.csv').open(encoding='utf-8-sig')))
raw = list(csv.DictReader((out/'raw.csv').open(encoding='utf8')))
assert len(build) == 4 and len(raw) == 200
assert {b['kind'] for b in build} == {'win32','femto','skia','gp'}


def pct95(values):
    return sorted(values)[math.ceil(.95*len(values))-1]


def loc(*files):
    lines = [s.strip() for f in files for s in (root/f).read_text(encoding='utf8').splitlines()]
    keep = [s for s in lines if s and not s.startswith('//')]
    return len(keep), sum('unsafe {' in s or 'unsafe extern' in s for s in keep)


def metrics(b):
    kind = b['kind']
    runs = [r for r in raw if r['kind']==kind]
    assert len(runs)==50
    binary = target/f'xlfix-{kind}.exe'
    assert hashlib.sha256(binary.read_bytes()).hexdigest().upper()==b['sha256']
    # Only the local UI executable. No installer, runtime or Excel registration.
    archive = binary.with_suffix('.zip')
    with ZipFile(archive,'w',ZIP_DEFLATED,compresslevel=9) as z:
        z.write(binary,binary.name)
    sources = {
        'win32':['../excel/desktop/src/ui.rs'],
        'gp':['src/gp.rs','src/shell.rs'],
        'slint':['src/sl.rs','ui/window.slint','src/shell.rs']
    }
    lines, unsafe = loc(*sources.get(kind,sources['slint']))
    res = dict(kind=kind,loc=lines,unsafe_sites=unsafe,deps=int(b['deps']),
               exe_mib=binary.stat().st_size/2**20,zip_mib=archive.stat().st_size/2**20)
    for case in ['external','saved']:
        items = [r for r in runs if r['mode']=='launch' and r['case']==case]
        assert sorted(int(r['round']) for r in items)==list(range(20))
        for field in ['visible_ms','painted_ms']:
            vals=[float(r[field]) for r in items]
            prefix=case+'_'+field
            res[prefix+'_p50']=median(vals)
            res[prefix+'_p95']=pct95(vals)
    idle = [r for r in runs if r['mode']=='idle']
    assert len(idle)==3
    for field in ['private_mib','rss_mib']:
        res[field]=median(float(r[field]) for r in idle)
    res['idle_core_pct']=sum(float(r['cpu_ms']) for r in idle)/sum(float(r['sample_s']) for r in idle)/10
    pick = [float(r['picker_ms']) for r in runs if r['mode']=='pick']
    assert len(pick)==5
    res['picker_p50_ms']=median(pick)
    return {k:round(v,3) if isinstance(v,float) else v for k,v in res.items()}


summary = [metrics(b) for b in build]
with (out/'summary.csv').open('w',encoding='utf8',newline='') as file:
    writer = csv.DictWriter(file,fieldnames=list(summary[0]))
    writer.writeheader()
    writer.writerows(summary)
print((out/'summary.csv').read_text(encoding='utf8'))
