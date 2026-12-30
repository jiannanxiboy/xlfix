"""Audit only these trusted, local sample pairs. Never export names or configuration values."""
import os
import argparse
import base64
import csv
import gzip
import hashlib
import re
import struct
import sys
import zlib
import xml.etree.ElementTree as ET
from pathlib import Path
from zipfile import ZipFile

sys.dont_write_bytecode = True
from check_dead_names import DEFINITION, WB

RUNS = Path(os.environ.get("XLFIX_RUNS") or ".local/runs")


def packed_parts(path, archive):
    """Hash the actual compressed payloads. Ignore only container headers and workbook.xml."""
    result = {}
    with path.open('rb') as f:
        for entry in archive.infolist():
            if entry.filename == WB:
                continue
            f.seek(entry.header_offset)
            header = f.read(30)
            assert header[:4] == b"PK\x03\x04" and not entry.flag_bits & 1
            f.seek(sum(struct.unpack('<HH', header[26:])), 1)
            digest = hashlib.sha256()
            left = entry.compress_size
            while left:
                data = f.read(min(left, 1 << 20))
                assert data
                digest.update(data)
                left -= len(data)
            result[entry.filename] = entry.compress_type, entry.file_size, entry.CRC, digest.digest()
    return result


def epm_options(items):
    """Count complete, decodable global WorkbookOptions documents only."""
    chunks = {}
    for e in items:
        m = re.fullmatch(r'EPMWorkbookOptions_(\d+)', e.get('name'), re.I)
        if m and e.get('localSheetId') is None:
            chunks[int(m[1])] = (e.text or '').strip('"')
    for last in range(1, len(chunks)+1):
        try:
            data = base64.b64decode(''.join(chunks[j] for j in range(1, last+1)), validate=True)
            if data[4:6] != b'\x1f\x8b':
                continue
            plain = gzip.decompress(data[4:])
            if len(plain) != int.from_bytes(data[:4], 'little'):
                continue
            obj = ET.fromstring(plain.decode('utf-8'))
            if obj.tag == "WorkbookOptions":
                return len(plain)
        except (KeyError, ValueError, EOFError, OSError, ET.ParseError, zlib.error):
            continue
    return 0


def digest(path):
    with path.open("rb") as f:
        return hashlib.file_digest(f, "sha256").hexdigest()


def verify(root, i, manifest):
    source = Path('repaired') / f'workbook{i}.xlsx'
    assert digest(source) == manifest[source.name]
    with ZipFile(source) as z:
        parts = packed_parts(source, z)
        xml = z.read(WB)
        order = z.namelist()
    names = ET.fromstring(xml).findall('.//{*}definedName')
    with (root/'inventory'/f'{i}.csv').open(encoding='utf-8-sig') as f:
        candidates = {r['name']: r['hidden'] for r in csv.DictReader(f)}
    for group in ('control', 'hidden', 'all'):
        path = root/group/source.name
        removed = {n for n, h in candidates.items() if group == 'all' or (group == 'hidden' and h == '1')}
        items = [e for e in names if e.get('name') in removed]
        assert len(items) == len(removed)
        keys = iter(e.get("name") for e in names)
        expected = DEFINITION.sub(lambda m: b"" if next(keys) in removed else m[0], xml)
        assert next(keys, None) is None
        with ZipFile(path) as z:
            assert z.namelist() == order and parts == packed_parts(path, z)
            actual = z.read(WB)
            assert actual == expected
        left = ET.fromstring(actual).findall('.//{*}definedName')
        assert len(left) + len(removed) == len(names)
        iq = [e for e in items if e.get('name').upper().startswith('IQ_')]
        yield {
            'sample': i, 'group': group, 'remaining': len(left), 'removed': len(items),
            'other_parts_unchanged': len(parts), 'file_bytes': path.stat().st_size,
            'xml_bytes': len(actual), 'iq_removed': len(iq),
            'iq_code_removed': sum(bool(re.fullmatch(r'"c[0-9]+"', e.text)) for e in iq),
            'epm_segments_removed': sum(n.upper().startswith('EPMWORKBOOKOPTIONS_') for n in removed),
            'solver_removed': sum(n.upper().startswith('SOLVER_') for n in removed),
            'epm_global_decoded_bytes': epm_options(left), 'sha256': digest(path),
        }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--root', type=Path, default=RUNS / "unused-lab")
    root = parser.parse_args().root
    with Path('docs/repaired.csv').open() as f:
        manifest = {r['file']: r['output_sha256'] for r in csv.DictReader(f)}
    rows = [r for i in range(1, 16) if i not in (5, 12) for r in verify(root, i, manifest)]
    with (root/'integrity.csv').open('w', newline='') as f:
        writer = csv.DictWriter(f, rows[0].keys(), lineterminator='\n')
        writer.writeheader()
        writer.writerows(rows)


if __name__ == '__main__':
    main()
