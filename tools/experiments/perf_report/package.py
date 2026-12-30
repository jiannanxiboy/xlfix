"""Build the anonymous 15-pair gallery and a self-contained, read-only local inspector."""
import argparse
import base64
import csv
import json
import re
from statistics import median

from build import ROOT, LAB, HERE, put
from measure import stable, sha, binary
from audit import compare

DEMO = ROOT / "docs/research/performance-report.html"
LIVE = ROOT / "dist/xlfix-performance.html"
PRIVATE = LAB / "diagnosis" / "checked"
MEASUREMENTS = ROOT / "docs/measurements/latest.json"

# Anonymization only. This label list is never used to select functions to inspect.
SAFE_LABELS = set("""ABS AND AVERAGE COUNTIFS DATE DAY EOMONTH EPMOLAPMEMBERO FIND GETPIVOTDATA
    IF IFERROR IFS INDEX LEFT MATCH MAX MID MIN MONTH NA OR RIGHT ROUND ROUNDDOWN SINGLE
    ROWS SUBTOTAL SUM SUMIF SUMIFS TRANSPOSE VLOOKUP XLOOKUP YEAR""".split())
FIELDS = """index bytes examined coverage rows cells content styled_empty errors na content_end
    content_right defined last_start hidden formatted band_left band_right band_dense formulas
    bodies formula_bytes large_areas shared_children arrays volatile refs
    lookup cross whole aggregates calls col_calls external_calls locations groups truncated""".split()
METRICS = """sheets defined_names ref_errors named_styles unused_names_local dead_names_candidates
    dead_names_candidate_keys formulas numbers label_sst xf names""".split()


def files():
    data = json.loads(MEASUREMENTS.read_bytes())
    with (ROOT / "docs/repaired.csv").open(encoding="utf-8-sig") as f:
        manifest = {r["file"]: r for r in csv.DictReader(f)}
    for name in sorted(manifest, key=lambda k: int(re.search(r"\d+", k)[0])):
        number = int(re.fullmatch(r"workbook(\d+)\.xlsx?", name)[1])
        record = data['samples'][name]
        trials = data['excel']['trials'][name]
        for directory, side, col in (('sample', 'input', 'sample_sha256'), ('repaired', 'output', 'output_sha256')):
            path = ROOT / directory / name
            fingerprint = sha(path.read_bytes())
            assert fingerprint == manifest[name][col] == record[side+'_sha256']
            ms = record[side+'_open_ms']
            values = trials[side+('_errors' if ms is None else '_ms')]
            assert len(values) == data['excel']['rounds']
            if ms is None:
                assert len(set(values)) == 1 and values[0] == record[side+'_open_error']
            else:
                assert median(values) == ms
            yield number, side, ms, path, fingerprint


def complete_example(path,mode,browser):
    """Obtain a full *lab* reference, separately from all timed runs.
    No retry or extra scan in the shipped observer or either HTML page.
    """
    from measure import run
    for attempt in range(3):
        data,stats=run(path,mode,'trial',browser)
        gaps=[s for s in data['report']['profile']['sheets'] if s['coverage']!='full']
        if not gaps:
            return data
        assert all(s['coverage'] in ('budget','sampled') for s in gaps)
        print('incomplete reference',path.name,mode,attempt+1,len(gaps),stats['us'],flush=True)
    raise ValueError(f'{path.name}: no complete {mode} example')


def observe():
    """Private lab data only. Check the same bytes against both engines and Excel's records."""
    from measure import Browser, run

    cache = {}
    with Browser() as browser:
        for _, _, _, path, fingerprint in files():
            if fingerprint in cache:
                continue
            native = complete_example(path, 'client', None)
            original, _ = run(path, 'client', 'base', None)
            web = complete_example(path, 'web', browser)
            assert native == web, (path.name, 'web and client summaries differ')
            profile = native['report'].pop('profile')
            assert original == native, (path.name, 'original plan changed')
            native['report']['profile'] = profile
            assert sha(path.read_bytes()) == fingerprint
            put(PRIVATE / (fingerprint + '.json'), stable(native))
            cache[fingerprint] = True
            print('checked', path.parent.name, path.name, flush=True)
    print('distinct inputs', len(cache))


def validate(obj):
    # Only generic function and coverage labels may appear in a public sheet row.
    if isinstance(obj, dict):
        for v in obj.values():
            validate(v)
    elif isinstance(obj, list):
        for v in obj:
            validate(v)
    elif isinstance(obj, str):
        assert obj == 'full' or obj in SAFE_LABELS
    else:
        assert obj is None or isinstance(obj, (int, bool))


CONTROL_DATA = ROOT/'docs/research/performance-calculation-controls.json'
REPEATS = ROOT/'docs/research/performance-calculation-times.csv'


def control_summaries(directory):
    """Publish the same anonymous counters for synthetic, cached file controls."""
    from measure import Browser, run
    from pathlib import Path
    work=Path(directory)
    summaries=[]
    with Browser() as browser:
        for kind in ('cached','contrast','search','setting'):
            for case in json.loads((work/(kind+'.json')).read_bytes()):
                assert case['side'] in ('cached','nochain','forced','always','search')
                assert re.fullmatch(r'workbook1(1[123789]|2[1234])\.xlsx',case['file'])
                path=work/'copies'/case['side']/case['file']
                assert sha(path.read_bytes())==case['sha']
                data,_=run(path,'client','trial',None)
                web,_=run(path,'web','trial',browser)
                base,_=run(path,'client','base',None)
                assert web==data
                p=data['report'].pop('profile')
                assert data==base
                assert not any('recovery' in item['goals'] or item['rule']=='compact-links'
                               for item in data['report']['findings'])
                assert all(s['coverage']=='full' for s in p['sheets'])
                assert p['saved_calculation']==(case['side'] in ('cached','nochain','search'))
                assert p['force_full']==(case['side']=='always')
                rows=[{k:s[k] for k in FIELDS} for s in p['sheets']]
                validate(rows)
                m=data['report']['metrics']
                profile={k:p[k] for k in ('manual','links','directories','saved_calculation','force_full','frequent')}
                profile['sheets']=rows
                summaries.append(dict(side=case['side'],name=case['name'],digest=case['sha'],
                    bytes=path.stat().st_size,metrics={k:m[k] for k in METRICS if k in m},profile=profile))
                print(case['side'],case['name'],rows[0]['formulas'],rows[0]['large_areas'],flush=True)
    put(CONTROL_DATA,stable(summaries))


def automatic_example(key, ident, filename):
    """One of two equal-sized formula populations, deliberately outside the 15 pairs."""
    records=json.loads(CONTROL_DATA.read_bytes())
    case=next(t for t in records if t['name']==key and t['side']=='cached')
    with REPEATS.open(encoding='utf-8-sig') as handle:
        rows=[r for r in csv.DictReader(handle) if r['sha256']==case['digest'] and r['quiet']=='1']
    assert len(rows)==6 and all(r['mode']=='-4105' for r in rows)
    assert all(r['study']=='cached' and r['side']==case['side'] and r['sample']==case['name'] for r in rows)
    keys={(int(r['sheet']),r['address']) for r in rows}
    assert len(keys)==2
    edits=[]
    for index,address in keys:
        assert re.fullmatch(r'[A-Z]{1,3}[1-9]\d{0,6}',address)
        probes=[r for r in rows if (int(r['sheet']),r['address'])==(index,address)]
        assert sorted(r['round'] for r in probes)==['1','2','3']
        # Excel applied the edit synchronously, before Value2 returned.
        assert all(r['pending']=='0' for r in probes)
        edits.append(dict(index=index,addr=address,ms=median(float(r['write_ms']) for r in probes)))
    edits.sort(key=lambda x:-x['ms'])
    timings=dict(open=median(float(r['open_ms']) for r in rows),
                 calc=dict(full=median(float(r['full_ms']) for r in rows),edits=edits,automatic=True))
    model=dict(name=filename,id=ident,findings=[],xls=False,profile=case['profile'],
               bytes=case['bytes'],metrics=case['metrics'])
    return model, timings


def calculation_records():
    """Real repeats are linked by file contents. Never pass durations to a verdict."""
    from collections import defaultdict
    path=REPEATS
    grouped=defaultdict(list)
    with path.open(encoding='utf-8-sig') as handle:
        for row in csv.DictReader(handle):
            if row['quiet']=='1' and (row['study'] in ('full','touch','automatic') or (
                row['study']=='focus' and ':' not in row['address'])):
                grouped[row['sha256']].append(row)
    result={}
    for digest, group in grouped.items():
        full=[x for x in group if x['study']=='full']
        assert sorted(x['round'] for x in full)==['1','2','3']
        ms=median(float(x['full_ms']) for x in full)
        cells,automatic=defaultdict(dict),defaultdict(dict)
        for x in group:
            if x['study']=='full':
                continue
            assert re.fullmatch(r'[A-Z]{1,3}[1-9]\d{0,6}',x['address'])
            key=int(x['sheet']),x['address']
            auto=x['study']=='automatic'
            if auto:
                assert x['mode']=='-4105' and x['pending']=='0'
            entry=(automatic if auto else cells)[key]
            assert x['round'] not in entry
            entry[x['round']]=float(x['write_ms' if auto else 'calc_ms'])
        assert all(set(a)=={'1','2','3'} for d in (cells,automatic) for a in d.values())
        if cells and full[0]['mode']=='-4105':
            assert cells.keys()==automatic.keys()
        else:
            assert not automatic
        probes=sorted((dict(index=k,addr=a,ms=median(values.values()))
                       for (k,a),values in (automatic or cells).items()),key=lambda x:-x['ms'])
        result[digest]=dict(full=ms,edits=probes,automatic=bool(automatic))
    return result


def check_benchmarks():
    """The output verification also proves which data and binaries were timed."""
    contents=DEMO.read_text(encoding='utf-8')
    assert inject(contents,'samples',samples())==contents
    builds={}
    for mode in ('web','client'):
        pairs=json.loads((LAB/'runs'/f'{mode}-trial-pairs.json').read_bytes())
        assert set(pairs)=={f'workbook{i}' for i in range(1,16)}
        hashes={k:sha(binary(mode,k).read_bytes()) for k in ('base','previous','trial')}
        for n,side,_,path,digest in files():
            if side!='input':
                continue
            if mode=='web' and n in (13,15):
                compare(n)
            pair=pairs[path.stem]
            p=json.loads((PRIVATE/(digest+'.json')).read_bytes())['report']['profile']
            assert pair['builds']==hashes and pair['sha']==digest and pair['report']==sha(stable(p))
            assert len(pair['rows'])>=12 and any(r['partial']==0 for r in pair['rows'])
            for r in pair['rows']:
                assert bool(r['partial'])==('limited' in r)
                if 'limited' not in r:
                    continue
                raw=(LAB/'runs'/'limited'/(r['limited']+'.json')).read_bytes()
                assert sha(raw)==r['limited']
                limited=json.loads(raw)
                for s,t in zip(limited['sheets'],p['sheets'],strict=True):
                    if s['coverage']=='full':
                        assert s==t
                    else:
                        assert s['coverage'] in ('budget','sampled') and s['formulas']<=t['formulas']
            builds[mode,n]=True
        auxiliary=LAB/'runs'/f'{mode}-trial-cached-pairs.json'
        if auxiliary.exists():
            from measure import cached_shapes
            controls=cached_shapes()
            records=json.loads(auxiliary.read_bytes())
            assert len(records)==len(controls) and {v['sha']for v in records.values()}==set(controls)
            for key,rec in records.items():
                ref=controls[rec['sha']]
                assert rec['builds']==hashes and len(rec['rows'])>=12
                assert any(not r['partial'] for r in rec['rows'])
                filename=f"{mode}-trial-cached-{key}.json"
                doc=json.loads((LAB/'runs'/filename).read_bytes())
                p=doc['profile']
                assert sha(stable(p))==rec['report']
                assert sha(stable(doc['original']))==rec['original']
                for name,expected in ref['profile'].items():
                    if name=='sheets':
                        assert [{k:s[k] for k in FIELDS} for s in p['sheets']]==expected
                    else:
                        assert p[name]==expected
                assert all(doc['original']['report']['metrics'][k]==v for k,v in ref['metrics'].items())
                for r in rec['rows']:
                    if 'limited' in r:
                        raw=(LAB/'runs'/'limited'/(r['limited']+'.json')).read_bytes()
                        assert sha(raw)==r['limited'] and r['partial']
                        for s,t in zip(json.loads(raw)['sheets'],p['sheets'],strict=True):
                            assert s==t or (s['coverage'] in ('sampled','budget') and s['formulas']<=t['formulas'])
            print(f'checked {len(records)} synthetic {mode} profiles against control fixtures',flush=True)
    assert len(builds)==30
    print('verified both measured builds for all 15 originals',flush=True)


def samples():
    recorded=calculation_records()
    excel = json.loads(MEASUREMENTS.read_bytes())['excel']
    books, copies, bench, rows, ordinals = [], [], [], [], {}
    original = {}
    for n, side, ms, path, digest in files():
        data = json.loads((PRIVATE/(digest+'.json')).read_bytes())
        report = data['report']
        p, m = report['profile'], report['metrics']
        indices = {}
        ids = []
        for s in p['sheets']:
            assert s['coverage'] == 'full' and s['index'] > 0
            indices[s['path']] = s['index']
            row = {k: s[k] for k in FIELDS}
            validate(row)
            idx = ordinals.setdefault(sha(stable(row)), len(rows))
            if idx == len(rows):
                rows.append(row)
            ids.append(idx)
        assert len(ids) == (m['sheets'] if report['format'] == 'xlsx' else 0)
        frequent = p.get('frequent', {})
        validate(frequent)
        findings = []
        for a in [*report['findings'], *report.get('optional', [])]:
            recovery = a['scope'] == 'repair' and 'recovery' in a['goals']
            if recovery or a['rule'] in ('compact-links','blank-styles','dead-names','unused-names'):
                assert re.fullmatch('[a-z-]+', a['rule'])
                part = re.fullmatch(r"xl/externalLinks/externalLink(\d+)\.xml", a['object'])
                findings.append(dict(part=int(part[1]) if part else 0, rule=a['rule'], count=a['count'], recovery=recovery,
                                     index=indices.get(a['object'], 0)))
        record = dict(id=n, name=path.name, bytes=path.stat().st_size, xls=report['format']=='xls',
                      metrics={k: m[k] for k in METRICS if k in m}, findings=findings,
                      profile=dict(sheets=ids, frequent=frequent, **{k:p[k] for k in
                          ('manual','saved_calculation','force_full','links','directories')}))
        timed=recorded.get(digest)
        assert (timed is None)==(ms is None)
        if side == 'input':
            original[n] = digest
            books.append(record)
            bench.append(dict(id=n, before=ms, beforeCalc=timed))
        else:
            copies.append(dict(**record, copy=True))
            bench[-1].update(after=ms, afterCalc=timed, same=digest==original[n])
    example,timing=automatic_example('single-input','auto','集中引用.xlsx')
    spread,spread_time=automatic_example('fixed-mid-data','spread','分列引用.xlsx')
    return dict(books=books,copies=copies,sheets=rows,example=example,spreadExample=spread,
                bench=dict(example=timing,spread=spread_time,date=excel['measured_at'][:10], version=excel['version'],
                           rounds=excel['rounds'], cases=bench))


def inject(text, tag, data):
    start = f'<script type="application/json" id="{tag}">'
    front, tail = text.split(start)
    return front+start+stable(data).decode().replace("<", r"\u003c")+tail[tail.index("</script>"):]


def package(refresh=False):
    page = DEMO.read_text("utf-8")
    if refresh:
        observe()
        page = inject(page, "samples", samples())
    for tag, file in (("verdicts", "verdict.js"), ("diagnostic-model", "performance.js")):
        marker = f'<script id="{tag}">'
        head, tail = page.split(marker)
        source = (ROOT / "clients/web/src" / file).read_text("utf-8")
        source = re.sub(r"(?m)^(?:import|export) \{[^\n]*$", "", source).strip()
        assert "</script" not in source.lower()
        page = head+marker+"\n"+source+"\n"+tail[tail.index("</script>"):]
    # Keep the read-only preview's wording aligned with the Web action dialog.
    ui = (ROOT / "clients/web/src/presentation.ts").read_text("utf-8")
    strings = ui.split("const copy: Record<string, Copy> = {")[1].split("\n}")[0]
    copy = {key: json.loads(row) for key, row in re.findall(
        r'^\s*"?([a-z-]+)"?: (\[.*\]),?$', strings, re.MULTILINE)}
    assert len(copy) == len(strings.strip().splitlines())
    page = inject(page, "action-copy", copy)
    put(DEMO, page.encode())
    data = dict(encoded=base64.b64encode(binary("web", "trial").read_bytes()).decode(),
                worker=(ROOT/"packages/sdk/src/worker.js").read_text("utf-8"))
    put(LIVE, inject(page, "engine", data).encode())
    for p in (DEMO, LIVE):
        print(p.name, p.stat().st_size, sha(p.read_bytes()))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--refresh", action="store_true", help="reinspect and verify each original and published copy")
    parser.add_argument("--controls",metavar="LAB_DIR",help="check the cached Excel test cases and export their counters")
    args = parser.parse_args()
    if args.controls:
        control_summaries(args.controls)
    if args.refresh or not args.controls:
        package(args.refresh)
