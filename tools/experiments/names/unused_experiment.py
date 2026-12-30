"""Generate EXPERIMENTAL copies from the fixed local XLSX fixtures.

This reproduces the unused-name preview, including false positives. It does
not implement a general-purpose cleanup rule. Keep the outputs in the local experiment directory.
"""
import os
import argparse
import collections
import csv
import hashlib
import re
import shutil
import subprocess
import sys
import time
import xml.etree.ElementTree as ET
import xml.parsers.expat as ex
from pathlib import Path
from zipfile import ZipFile

sys.dont_write_bytecode = True
from check_dead_names import blocks, WB, DEFINITION, column
from review_dead_names import category

RUNS = Path(os.environ.get("XLFIX_RUNS") or ".local/runs")

TOKEN = re.compile(r'[\w.\\]+')
EMPTY = re.compile(rb'<c r="[A-Z]{1,3}\d+" s="\d+"/>')
GROUPS = ('control', 'hidden', 'all')
SAMPLES = (1, 2, 3, 4, 9, 6, 13, 7, 10, 11, 15, 8, 14)


def hidden(e):
    return e.get('hidden') in ('1', 'true')


def candidates(names):
    groups = collections.Counter(e.get('name').upper() for e in names)
    result = {}
    for e in names:
        key = e.get('name').upper()
        if (groups[key] == 1 and category(key) == 'eligible'
                and e.text and '#REF!' not in e.text.upper()
                and set(e.attrib) <= {'name', 'hidden', 'localSheetId'}
                and not key.startswith(('EXTERNALDATA_', '_XL', '_X0'))):
            result[key] = e
    return result


def record_cell(bounds, sheet, cell):
    letters, digits = re.fullmatch(r'([A-Z]+)([0-9]+)', cell).groups()
    col = 0
    for ch in letters:
        col = col * 26 + ord(ch) - 64
    row = int(digits)
    key = sheet, (row-1)//1024, (col-1)//64
    b = bounds.setdefault(key, [col, row, col, row])
    b[:] = min(b[0], col), min(b[1], row), max(b[2], col), max(b[3], row)


def scan(z, pool, book, bounds, totals, *, token=None):
    rels = {e.get('Id'): e.get('Target') for e in ET.fromstring(z.read('xl/_rels/workbook.xml.rels'))}
    sheets = {}
    for j, e in enumerate(book.findall('.//{*}sheet'), 1):
        rel = next(v for k, v in e.attrib.items() if k.endswith('}id'))
        target = rels[rel]
        sheets[target[1:] if target.startswith('/') else 'xl/' + target] = j

    hits = set()

    def check(s):
        # Preserve the historical experiment's uppercasing order. The
        # independent engine audit supplies its Unicode-aware tokenizer.
        words = TOKEN.findall(s.upper()) if token is None else map(str.upper, token.findall(s))
        for word in words:
            if word in pool:
                hits.add(word)

    for path in z.namelist():
        if not path.endswith(('.xml', '.rels', '.vml')):
            continue
        parser = ex.ParserCreate(namespace_separator='|')
        parser.buffer_text = True
        stack = []
        sheet = sheets.get(path)
        cell = None

        def start(name, attrs):
            nonlocal cell
            tag = name.split('|')[-1]
            if sheet and tag == 'c':
                cell = attrs.get('r')
            if sheet and tag in ('f', 'v', 'is') and stack and stack[-1] == 'c':
                if tag == 'f':
                    totals['formulas'] += 1
                if cell:
                    record_cell(bounds, sheet, cell)
                    cell = None
            stack.append(tag)
            for k, v in attrs.items():
                if path == WB and k == 'name' and stack[-2:] == ['definedNames', 'definedName']:
                    continue
                if tag in ('row', 'c') and k in ('s', 'r', 't', 'spans', 'ht'):
                    continue
                check(v)

        def text(s):
            if s and not (s[0] in '0123456789-.' and stack and stack[-1] == 'v'
                          and re.fullmatch(r'[0-9E+.\-]+', s)):
                check(s)

        parser.StartElementHandler = start
        parser.EndElementHandler = lambda name: stack.pop()
        parser.CharacterDataHandler = text
        if path.startswith('xl/worksheets/') and z.getinfo(path).file_size > 120 << 20:
            # Skip only self-closing styled blanks; never change the file.
            for data in blocks(z, path):
                parser.Parse(EMPTY.sub(b'', data), False)
            parser.Parse(b'', True)
        else:
            with z.open(path) as f:
                parser.ParseFile(f)
    return hits


def kind(value):
    if value.startswith('"'):
        return 'text'
    if value.startswith('{'):
        return 'array'
    if re.search(r'\[\d+\]', value):
        return 'external'
    if '!' in value:
        return 'range'
    return 'number' if re.fullmatch(r'[+.\d-]+', value) else 'other'


def rewrite(exe, source, xml, names, removed, raw, output):
    keys = iter(e.get('name').upper() for e in names)
    data = DEFINITION.sub(lambda m: b'' if next(keys) in removed else m[0], xml)
    assert next(keys, None) is None
    assert len(ET.fromstring(data).findall('.//{*}definedName')) == len(names) - len(removed)
    raw.write_bytes(data)
    subprocess.run([exe, source, raw, output], check=True)


def experiment(base, i, manifest, ranges):
    source = Path('repaired') / f'workbook{i}.xlsx'
    with source.open('rb') as f:
        assert hashlib.file_digest(f, 'sha256').hexdigest() == manifest[source.name]
    with ZipFile(source) as z:
        xml = z.read(WB)
        book = ET.fromstring(xml)
        names = book.findall('.//{*}definedName')
        pool = candidates(names)
        bounds = {}
        totals = collections.Counter()
        t = time.monotonic()
        possible = set(pool) - scan(z, pool, book, bounds, totals) if pool else set()
        elapsed = round(1000 * (time.monotonic()-t))
        invisible = {n for n in possible if hidden(pool[n])}
        report = [i, len(names), len(invisible), len(possible - invisible), len(possible),
                  totals['formulas'], elapsed, source.stat().st_size]
        for (sheet, _, _), (left, top, right, bottom) in sorted(bounds.items()):
            ranges.writerow([i, sheet, f'{column(left)}{top}:{column(right)}{bottom}'])
        with (base/'inventory'/f'{i}.csv').open('w', encoding='utf-8-sig', newline='') as f:
            audit = csv.writer(f)
            audit.writerow(['name', 'localSheetId', 'hidden', 'kind'])
            for name in sorted(possible):
                e = pool[name]
                audit.writerow([e.get('name'), e.get('localSheetId', ''), int(hidden(e)), kind(e.text)])

        for group, removed in zip(GROUPS, (set(), invisible, possible)):
            output = base/group/source.name
            if not possible or (not removed and group != 'control'):
                shutil.copyfile(source if not possible else base/'control'/source.name, output)
            elif group == 'all' and possible == invisible:
                shutil.copyfile(base/'hidden'/source.name, output)
            else:
                rewrite(base/'build/release/unused_zip.exe', source, xml, names, removed,
                        base/'raw'/f'{i}-{group}.xml', output)
            with ZipFile(output) as dest:
                assert dest.namelist() == z.namelist()
                assert all(z.getinfo(n).CRC == dest.getinfo(n).CRC for n in z.namelist() if n != WB)
                kept = [ET.tostring(e) for e in names if e.get('name').upper() not in removed]
                assert [ET.tostring(e) for e in ET.fromstring(dest.read(WB)).findall('.//{*}definedName')] == kept
                if not removed:
                    assert xml == dest.read(WB)
                report.extend([output.stat().st_size, dest.getinfo(WB).compress_size])
        return report


def split_hidden(base):
    """Two disjoint subsets of the hidden arm for a small follow-up comparison."""
    root = base/'split'
    for group in ('control', 'codes', 'rest', 'raw'):
        (root/group).mkdir(parents=True)
    shutil.copyfile(base/'ranges.csv', root/'ranges.csv')
    details = []
    for i in (7, 10):
        source = base/'control'/f'workbook{i}.xlsx'
        shutil.copyfile(source, root/'control'/source.name)
        with (base/'inventory'/f'{i}.csv').open(encoding='utf-8-sig') as f:
            pool = {r['name'].upper() for r in csv.DictReader(f) if r['hidden'] == '1'}
        with ZipFile(source) as z:
            xml = z.read(WB)
            names = ET.fromstring(xml).findall('.//{*}definedName')
            codes = {e.get('name').upper() for e in names
                     if e.get('name').upper().startswith('IQ_') and re.fullmatch(r'"c[0-9]+"', e.text or '')}
            codes &= pool
            for group, removed in [('control', set()), ('codes', codes), ('rest', pool-codes)]:
                output = root/group/source.name
                if removed:
                    rewrite(base/'build/release/unused_zip.exe', source, xml, names, removed,
                            root/'raw'/f'{i}-{group}.xml', output)
                with ZipFile(output) as dest:
                    assert z.namelist() == dest.namelist()
                    assert all(z.getinfo(n).CRC == dest.getinfo(n).CRC for n in z.namelist() if n != WB)
                    if removed:
                        assert dest.read(WB) == (root/'raw'/f'{i}-{group}.xml').read_bytes()
                details.append([i, group, len(removed), output.stat().st_size])
    with (root/'counts.csv').open('x', newline='') as f:
        writer = csv.writer(f, lineterminator='\n')
        writer.writerow(['sample', 'group', 'removed', 'bytes'])
        writer.writerows(details)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--root', type=Path, default=RUNS / "unused-lab")
    parser.add_argument('--split', action='store_true', help='Split hidden candidates in samples 7 and 10')
    args = parser.parse_args()
    base = args.root
    if args.split:
        return split_hidden(base)
    for group in (*GROUPS, 'raw', 'inventory'):
        (base/group).mkdir(parents=True)
    with Path('docs/repaired.csv').open() as f:
        manifest = {r['file']: r['output_sha256'] for r in csv.DictReader(f)}
    with (base/'ranges.csv').open('x', newline='') as f, (base/'counts.csv').open('x', newline='') as h:
        ranges = csv.writer(f, lineterminator='\n')
        ranges.writerow(['sample', 'sheet', 'address'])
        out = csv.writer(h, lineterminator='\n')
        out.writerow(['sample', 'names', 'hidden', 'visible', 'all', 'formulas', 'scan_ms',
                      'original_bytes', 'control_bytes', 'control_xml_deflated', 'hidden_bytes',
                      'hidden_xml_deflated', 'all_bytes', 'all_xml_deflated'])
        for i in SAMPLES:
            row = experiment(base, i, manifest, ranges)
            print(row, flush=True)
            out.writerow(row)
            f.flush()
            h.flush()


if __name__ == '__main__':
    main()
