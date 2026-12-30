"""Local experiment only. Stress-test the shadowing guard on the two fixed
fixtures, never on user-selected workbooks. Use a fresh directory for each run.
"""
import os
import argparse
import csv
import hashlib
import re
import shutil
import sys
import xml.etree.ElementTree as ET
from collections import Counter
from pathlib import Path
from zipfile import ZipFile, ZIP_DEFLATED

sys.dont_write_bytecode = True
from check_dead_names import WB, DEFINITION
from review_dead_names import audit, category

RUNS = Path(os.environ.get("XLFIX_RUNS") or ".local/runs")


def digest(path):
    with path.open('rb') as f:
        return hashlib.file_digest(f, 'sha256').hexdigest()


def inspect(path):
    with ZipFile(path) as z:
        xml = z.read(WB)
    book = ET.fromstring(xml)
    items = book.findall('.//{*}definedName')
    rows = {(e.get('name').upper(), e.get('localSheetId')): e for e in items}
    assert len(rows) == len(items)
    errors = {k for k, e in rows.items() if e.text == '#REF!'}
    shadows = {(n, s) for n, s in errors if category(n) == 'eligible' and s is not None
               and (n, None) in rows and rows[n, None].text != '#REF!'}
    counts = Counter('shadow' if k in shadows else category(k[0]) for k in errors)
    report = dict(names=len(rows), pure=len(errors), shadow=len(shadows),
                  single=counts['single'], reserved=counts['reserved'],
                  unsupported=counts['unsupported'], other_eligible=counts['eligible'])
    return xml, rows, shadows, report


def trial(source, output, xml, rows, gone):
    keys = iter(rows)
    data = DEFINITION.sub(lambda m: b'' if next(keys) in gone else m[0], xml)
    assert next(keys, None) is None
    with ZipFile(source) as z, ZipFile(output, 'x', ZIP_DEFLATED, compresslevel=1) as dest:
        for name in z.namelist():
            if name == WB:
                dest.writestr(WB, data)
            else:
                with z.open(name) as a, dest.open(name, 'w') as b:
                    shutil.copyfileobj(a, b, length=4 << 20)
    with ZipFile(source) as a, ZipFile(output) as b:
        assert a.namelist() == b.namelist()
        for name in a.namelist():
            if name == WB:
                assert b.read(WB) == data
                continue
            with a.open(name) as x, b.open(name) as y:
                assert hashlib.file_digest(x, 'sha256').digest() == hashlib.file_digest(y, 'sha256').digest()
    _, after, _, summary = inspect(output)
    assert rows.keys() - gone == after.keys() and summary['pure'] == 6


def cache_trial(root, i):
    """Replace only absent external cache cells with 42. Do not refresh a source."""
    from collections import defaultdict
    filename = f'workbook{i}.xlsx'
    path = root/'before'/filename
    xml, rows, gone, _ = inspect(path)
    groups = Counter(rows[n, None].text for n, s in gone)
    targets = defaultdict(lambda: defaultdict(set))
    index = []
    with ZipFile(path) as z:
        rels = {r.get('Id'): r.get('Target') for r in ET.fromstring(z.read('xl/_rels/workbook.xml.rels'))}
        refs = ET.fromstring(xml).findall('.//{*}externalReference')
        for value, count in groups.most_common():
            ext, sheet, addr = re.fullmatch(r"'?\[(\d+)\](.*?)'?!([^!]+!?)", value).groups()
            r = refs[int(ext)-1]
            part = 'xl/' + rels[next(v for k,v in r.attrib.items() if k.endswith('}id'))]
            link = ET.fromstring(z.read(part))
            titles = [e.get('val') for e in link.findall('.//{*}sheetName')]
            slot = titles.index(sheet)
            cache, = [e for e in link.findall('.//{*}sheetData') if int(e.get('sheetId')) == slot]
            assert cache.get('refreshError') == '1' and not cache.findall('.//{*}cell')
            kind = 'broken' if addr == '#REF!' else 'range' if ':' in addr else 'cell'
            index.append([i, ext, slot, kind, count, len(cache.findall('.//{*}cell')), cache.get('refreshError')])
            if kind != 'broken':
                targets[part][slot].add(addr.split(':')[0].replace('$', ''))
    with (root/f'cache{i}.csv').open('w', newline='') as f:
        out = csv.writer(f, lineterminator='\n')
        out.writerow(['sample','external','sheet_id','kind','definitions','cells','refresh_error'])
        out.writerows(index)
    for stage in ('before', 'after'):
        dest = root/'cache'/stage
        dest.mkdir(parents=True, exist_ok=True)
        with ZipFile(root/stage/filename) as z, ZipFile(dest/filename, 'x', ZIP_DEFLATED, compresslevel=1) as out:
            for name in z.namelist():
                if name not in targets:
                    with z.open(name) as x, out.open(name, 'w') as y:
                        shutil.copyfileobj(x, y, length=4 << 20)
                    continue
                data = z.read(name).decode('utf8')
                for slot, addresses in targets[name].items():
                    needle = f'<sheetData sheetId="{slot}" refreshError="1"/>'
                    assert data.count(needle) == 1
                    lines = defaultdict(list)
                    for address in sorted(addresses):
                        col, row = re.fullmatch('([A-Z]+)([0-9]+)', address).groups()
                        lines[int(row)].append(f'<cell r="{col}{row}" t="n"><v>42</v></cell>')
                    body = ''.join(f'<row r="{n}">{"".join(lines[n])}</row>' for n in sorted(lines))
                    data = data.replace(needle, f'<sheetData sheetId="{slot}">{body}</sheetData>')
                out.writestr(name, data)
        with ZipFile(root/stage/filename) as old, ZipFile(dest/filename) as new:
            assert old.namelist() == new.namelist() and old.read(WB) == new.read(WB)
            assert {part for part in old.namelist() if old.getinfo(part).CRC != new.getinfo(part).CRC} == set(targets)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--root', type=Path, default=RUNS / "name-shadow")
    parser.add_argument('--baseline', type=Path, default=RUNS / "single-char")
    args = parser.parse_args()
    root = args.root
    root.mkdir(parents=True)
    (root/'before').mkdir()
    (root/'after').mkdir()
    reference = Path('docs/archive/measurements/single-char-names/counts.csv')
    with reference.open() as f:
        manifest = {int(r['sample']): r['after_sha256'] for r in csv.DictReader(f)}
    with (args.baseline / "ranges.csv").open() as src, (root/'ranges.csv').open('w', newline='') as dst:
        writer = csv.writer(dst)
        for row in csv.reader(src):
            if row[0] in ('sample', '8', '14'):
                writer.writerow(row)
    reports = []
    references = []
    fields = ['pure', 'reserved', 'unsupported', 'possible', 'single_address',
              'single_unseen', 'single_possible', 'local_with_different_global', 'address', 'function']
    probes = []
    for i in (7, 8, 10, 11, 14):
        file = f'workbook{i}.xlsx'
        path = args.baseline / "after" / file
        assert digest(path) == manifest[i]
        xml, rows, gone, report = inspect(path)
        reports.append(dict(sample=i, **report))
        with ZipFile(path) as z:
            evidence = audit(z)
        assert sum(evidence[k] for k in fields[1:]) == report['pure']
        assert evidence['local_with_different_global'] == report['shadow']
        references.append([i] + [evidence[k] for k in fields])
        print(i, report, flush=True)
        if i not in (8, 14):
            continue
        assert len(gone) == 1538 and all(s == '5' for n, s in gone)
        assert all(re.fullmatch(r'[\w.]+', n) and len(n) < 128 for n, s in gone)
        groups = Counter(rows[n, None].text for n, s in gone)
        assert len(groups) == 24
        seen = set()
        for n, s in sorted(gone):
            glob = rows[n, None].text
            assert re.match(r"^'?\[\d+\].+!", glob)
            kind = 'broken' if glob.endswith('!#REF!') else 'range' if ':' in glob else 'cell'
            probes.append([i, int(s)+1, n, kind, groups[glob], int(glob not in seen), glob.partition('!')[2]])
            seen.add(glob)
        shutil.copyfile(path, root/'before'/file)
        trial(path, root/'after'/file, xml, rows, gone)
        print(i, 'verified', digest(root/'after'/file), flush=True)
    with (root/'probes.csv').open('w', encoding='utf-8-sig', newline='') as f:
        writer = csv.writer(f)
        writer.writerow(['sample', 'sheet', 'token', 'kind', 'weight', 'representative', 'address'])
        writer.writerows(probes)
    with (root/'references.csv').open('w', newline='') as f:
        writer = csv.writer(f, lineterminator='\n')
        writer.writerow(['sample'] + fields)
        writer.writerows(references)
    with (root/'residual.csv').open('w', newline='') as f:
        writer = csv.DictWriter(f, reports[0].keys(), lineterminator='\n')
        writer.writeheader()
        writer.writerows(reports)

    for i in (8, 14):
        cache_trial(root, i)


if __name__ == '__main__':
    main()
