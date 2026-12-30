"""Offline study of text literals in trusted XLSX fixtures. Never export payloads.

The detector sees only literal values grouped by scope. Names are used solely
for verifying that the same definitions survive an optional optimization.
"""
import argparse
import base64
import binascii
import csv
import hashlib
import itertools
import json
import re
import sys
import xml.etree.ElementTree as ET
import zlib
from collections import Counter, defaultdict
from pathlib import Path
from zipfile import ZipFile

sys.dont_write_bytecode = True
from check_dead_names import WB

# Resource bounds for this local experiment, not Excel format limits.
MAX_BYTES = 4 << 20
WINDOW = 128
LITERAL = re.compile(r'"((?:[^"]|"")*)"')
FIELDS = ("hidden documents global_docs local_docs expanded_bytes verified_fragments "
          "verified_alnum unresolved_headers paths simple simple_letter_digits "
          "letter_digits_base64 letter_digits_a1 other removed_series").split()


def structured(data):
    try:
        text = data.decode("utf-8-sig")
    except UnicodeDecodeError:
        return False
    try:
        ET.fromstring(text)
        return True
    except (ET.ParseError, ValueError):
        pass
    try:
        return isinstance(json.loads(text), (dict, list))
    except (ValueError, RecursionError):
        return False


def decode(value):
    if not value or len(value) > MAX_BYTES:
        return None
    try:
        raw = base64.b64decode(value, validate=True)
    except (binascii.Error, ValueError):
        return None
    return raw if base64.b64encode(raw).decode("ascii") == value else None


def header(raw):
    # gzip member, optionally preceded by a little-endian decoded byte count.
    for pos in (0, 4):
        if raw[pos:pos + 3] == b"\x1f\x8b\x08":
            return pos
    return None


def verify(raw, offset):
    size = int.from_bytes(raw[:offset], "little") if offset else None
    try:
        inflater = zlib.decompressobj(31)
        plain = inflater.decompress(raw[offset:], MAX_BYTES + 1)
    except zlib.error:
        return None
    if not inflater.eof or inflater.unused_data or len(plain) > MAX_BYTES:
        return None
    if size is not None and size != len(plain):
        return None
    return plain if structured(plain) else None


def recover(blocks, start, pos):
    # Try storage order, then equal-sized chunks with a shorter final
    # chunk. A tail may precede middle chunks in workbook XML order.
    window = blocks[start:start + WINDOW]
    width = len(window[0][1])
    raw, indices = bytearray(), []
    for index, data in window:
        if len(raw) + len(data) > MAX_BYTES:
            break
        indices.append(index)
        raw.extend(data)
        plain = verify(raw, pos)
        if plain is not None:
            return tuple(indices), plain
    # Only use a shorter block as the final fragment if the complete
    # document validates. A different short block may be unrelated data.
    raw, indices = bytearray(), []
    tails = []
    for index, data in window:
        if len(data) == width and len(raw) + width <= MAX_BYTES:
            raw.extend(data)
            indices.append(index)
        elif len(data) < width:
            tails.append((index, data))
    for index, data in tails:
        plain = verify(raw + data, pos)
        if plain is not None:
            return (*indices, index), plain
    return None


def documents(values):
    """Return confirmed documents and unresolved gzip headers, never a delete list."""
    confirmed, unresolved, blocks = [], set(), []
    for index, text in enumerate(values):
        raw = decode(text)
        if raw is not None:
            blocks.append((index, raw))
        if structured(text.encode("utf8")):
            confirmed.append(((index,), text.encode("utf8")))
    for start, (index, data) in enumerate(blocks):
        pos = header(data)
        if pos is None:
            continue
        result = recover(blocks, start, pos)
        if result is None:
            unresolved.add(index)
        else:
            confirmed.append(result)
    return confirmed, unresolved


def literals(path):
    with ZipFile(path) as z:
        items = ET.fromstring(z.read(WB)).findall(".//{*}definedName")
    result = defaultdict(list)
    for e in items:
        match = LITERAL.fullmatch((e.text or "").strip())
        if match:
            result[e.get("localSheetId")].append((
                e.get("name"), e.get("hidden") in ("1", "true"),
                match[1].replace('""', '"')))
    return result


def check_series(rows):
    """Independently check each removed run using distinct numeric values."""
    patterns = defaultdict(set)
    for _, hidden, value in rows:
        m = re.fullmatch(r"([a-zA-Z]*)([0-9]+)([a-zA-Z]*)", value)
        if not hidden or not m or not (m[1] or m[3]) or decode(value) is not None:
            raise ValueError("Unexpected hidden text removal")
        if len(m[2]) > 20 or str(int(m[2])) != m[2] or int(m[2]) >= 2**64:
            raise ValueError("Invalid ordinal")
        patterns[m[1], m[3]].add(int(m[2]))
    for numbers in patterns.values():
        # In a consecutive sequence the difference from its index is fixed.
        for _, run in itertools.groupby(enumerate(sorted(numbers)), lambda item: item[1] - item[0]):
            if len(list(run)) < 8:
                raise ValueError("Missing series evidence")


def audit(source, output, *, allow_series=False):
    counts = Counter()
    src, dst = literals(source), literals(output)
    recovered_words, removed_words = set(), set()
    for scope, rows in src.items():
        docs, unresolved = documents([v for _, _, v in rows])
        verified = {i for indices, _ in docs for i in indices}
        after = dst[scope]
        # Verify the fragments themselves as well as reconstructed contents.
        if Counter(rows[i] for i in verified) - Counter(after):
            raise ValueError(f"Lost protected text in {source.name}")
        removed = Counter(r for r in rows if r[1]) - Counter(after)
        if removed and not allow_series:
            raise ValueError(f"Lost hidden text in {source.name}")
        check_series(removed)
        counts["removed_series"] += removed.total()
        for name, _, value in removed:
            removed_words.update((name.upper(), value.upper()))
        for _, data in docs:
            recovered_words.update(w.upper() for w in re.findall(r"[\w.\\]+", data.decode("utf-8-sig")))
        def fingerprints(records):
            return Counter(hashlib.sha256(data).digest() for _, data in records)
        if fingerprints(docs) != fingerprints(documents([v for _, _, v in after])[0]):
            raise ValueError(f"Document changed in {source.name}")
        counts["documents"] += len(docs)
        counts["global_docs" if scope is None else "local_docs"] += len(docs)
        counts["expanded_bytes"] += sum(len(data) for _, data in docs)
        counts["unresolved_headers"] += len(unresolved)
        for i, (_, hidden, value) in enumerate(rows):
            if not hidden:
                continue
            counts["hidden"] += 1
            if i in verified:
                counts["verified_fragments"] += 1
                counts["verified_alnum"] += value.isalnum()
            elif re.fullmatch(r"(?:[A-Za-z]:[\\/]|\\\\|[A-Za-z][A-Za-z0-9+.-]*://)\S.*", value):
                counts["paths"] += 1
            elif value.isalnum():
                counts["simple"] += 1
                if re.fullmatch(r"[A-Za-z][0-9]+", value):
                    counts["simple_letter_digits"] += 1
                    counts["letter_digits_base64"] += decode(value) is not None
                    counts["letter_digits_a1"] += bool(
                        re.fullmatch(r"[A-Za-z][1-9][0-9]{0,6}", value)
                        and int(value[1:]) <= 1_048_576)
            else:
                counts["other"] += 1
    if recovered_words & removed_words:
        raise ValueError(f"Review possible reference inside decoded document in {source.name}")
    return counts


if __name__ == "__main__":
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument("--after", type=Path, required=True)
    cli.add_argument("--allow-series", action="store_true")
    args = cli.parse_args()
    writer = csv.writer(sys.stdout, lineterminator="\n")
    writer.writerow(["sample", *FIELDS])
    for source in sorted(Path("sample").glob("workbook*.xlsx"), key=lambda f: int(f.stem[8:])):
        values = audit(source, args.after / source.name, allow_series=args.allow_series)
        writer.writerow([source.stem[8:], *(values[key] for key in FIELDS)])
