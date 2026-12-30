"""Historical ASCII-rule audit. Requires the pre-refactor XLSX pairs. Print aggregates only.

Replay the ASCII scanner on the original package, keeping ALL hit sources
instead of stopping at the first. Verify the resulting workbook.xml bytewise.
The extra formula scan is a lexical cross-check, not an Excel evaluator.
"""
import argparse
import os
import csv
import hashlib
import re
import xml.etree.ElementTree as ET
from collections import Counter, defaultdict
from pathlib import Path
from zipfile import ZipFile

RUNS = Path(os.environ.get("XLFIX_RUNS") or ".local/runs")

WB = "xl/workbook.xml"
BROKEN = re.compile(r'<definedName name="([A-Za-z_][A-Za-z0-9_.]*)"[^>]*>#REF!</definedName>')
TOKEN = re.compile(r"[A-Za-z_][A-Za-z0-9_.]*")
HAN = re.compile(r"[\u3400-\u4dbf\u4e00-\u9fff\uf900-\ufaff\U00020000-\U0002fa1f]")
DEF = re.compile(r'<definedName name="([^"]+)"[^>]*>([^<]*)</definedName>')
FORMULA = re.compile(
    r'<(?:[\w.]+:)?(f|formula[12]?|calculatedColumnFormula|totalsRowFormula)'
    r'(?:\s[^>]*)?(?<!/)>([^<]*)</(?:[\w.]+:)?\1>'
)
QUOTED = re.compile(r""""(?:[^"]|"")*"|'(?:[^']|'')*'""")
COLUMNS = re.compile(r"(?<![\w.])\$?[a-z]{1,3}:\$?[a-z]{1,3}(?![\w.])")
WORD = re.compile(r"(?<![\w.$\\])[\w.\\]+(?![\w.$\\!(])")
# In the large sample sheets the Rust stream removes distant styled blanks.
BLANK = re.compile(rb'<c r="(?:I[W-Z]|[J-Z][A-Z]|[A-Z]{3})[0-9]+" s="[0-9]+"/>')


def category(n):
    if HAN.search(n):
        return "han"
    if not TOKEN.fullmatch(n):
        return "other_id"
    if len(n) == 1:
        return "single"
    if n.startswith(("_xlnm.", "_xlfn.")):
        return "reserved"
    return "ascii"


def definitions(xml):
    return [(e.attrib["name"], e.get("localSheetId"), e.text or "", e.get("hidden") in ("1", "true"))
            for e in ET.fromstring(xml).iterfind(".//{*}definedName")]


def parts(z, path):
    if not (path.startswith("xl/worksheets/sheet") and z.getinfo(path).file_size > 128 << 20):
        data = z.read(path)
        yield data.decode("utf-16" if data.startswith(b"\xff\xfe") else "utf-8")
        return
    with z.open(path) as src:
        carry = b""
        while block := src.read(4 << 20):
            block = carry + block
            end = block.rfind(b"</row>") + 6
            if end < 6:
                carry = block
                continue
            carry = block[end:]
            yield BLANK.sub(b"", block[:end]).replace(b' spans="1:16372"', b"").decode()
        yield carry.decode()


def sources(z, fixed, xml, candidates):
    hits = defaultdict(set)
    bare = set()

    def record(kind, text):
        # Lowercase ASCII tokens only, as in Names::protect.
        hits[kind].update(candidates.intersection(map(str.lower, TOKEN.findall(text))))

    def formula(text):
        # Discard quoted strings and sheet qualifiers, function calls and
        # absolute A1 column fragments. Keep ambiguous tokens for review.
        if "&" in text:
            text = ET.fromstring(f"<f>{text}</f>").text or ""
        text = QUOTED.sub(" ", text).lower().replace("#name?", " ")
        bare.update(WORD.findall(COLUMNS.sub(" ", text)))

    def inspect_def(m):
        record("attribute", m[1])
        record("markup", m[0].split(">", 1)[0].replace('name="' + m[1] + '"', 'name=""'))
        record("array" if m[2].startswith("{") else "expression", m[2])
        formula(m[2])
        return "</definedName>"

    rest = BROKEN.sub("", xml)
    markup, count = DEF.subn(inspect_def, rest)
    assert rest.count("<definedName ") == count
    record("workbook", markup)
    for path in z.namelist():
        if path == WB or not path.endswith((".xml", ".rels", ".vml")):
            continue
        if path.startswith("xl/externalLinks/") and path.endswith(".xml"):
            for text in parts(fixed, path):
                record("external_after", text)
            kind = "external"
        elif path == "xl/sharedStrings.xml":
            kind = "strings"
        elif path.startswith("xl/worksheets/sheet"):
            kind = "sheet"
        else:
            kind = "other"
        for text in parts(z, path):
            record(kind, text)
            for m in FORMULA.finditer(text):
                formula(m[2])
    after = hits.pop("external_after", set())
    newly_unused = hits["external"] - after
    by_name = defaultdict(set)
    for kind, names in hits.items():
        for n in names:
            by_name[n].add(kind)
    return by_name, newly_unused, bare


def audit(z, fixed):
    original = z.read(WB).decode()
    output = fixed.read(WB).decode()
    before = definitions(original)
    rows = definitions(output)
    ref = [(n, s, h) for n, s, t, h in rows if t == "#REF!"]
    counts = Counter(category(n) for n, _, _ in ref)
    compound = [t for _, _, t, _ in rows if "#REF!" in t and t != "#REF!"]
    print("before", len(before), "after", len(rows),
          "pure", len(ref), dict(counts), "compound", len(compound),
          "union", sum(bool(re.fullmatch(r"#REF!(,#REF!)+", t)) for t in compound),
          "arrays", sum(t.startswith("{") for _, _, t, _ in rows))
    if len(before) <= 10000:
        return
    removed = Counter(before) - Counter(rows)
    print("removed", removed.total(), "not_hidden", sum(c for (*_, h), c in removed.items() if not h))
    candidates = {n.lower() for n in BROKEN.findall(original) if category(n) == "ascii"}
    evidence, lost, bare = sources(z, fixed, original, candidates)
    remove = candidates - evidence.keys()
    assert BROKEN.sub(lambda m: "" if m[1].lower() in remove else m[0], original) == output
    ascii_rows = Counter(n.lower() for n, _, _ in ref if category(n) == "ascii")
    assert ascii_rows.keys() == evidence.keys()
    print("ascii_keys", len(ascii_rows),
          "ascii_local", sum(s is not None and category(n) == "ascii" for n, s, _ in ref),
          "han_multi", sum(len(n) > 1 and bool(HAN.search(n)) for n, _, _ in ref),
          "han_multi_hidden", sum(len(n) > 1 and bool(HAN.search(n)) and h for n, _, h in ref))
    groups, keys = Counter(), Counter()
    for n, count in ascii_rows.items():
        kinds = evidence[n]
        group = next(iter(kinds)) if len(kinds) == 1 else "multiple"
        groups[group] += count
        keys[group] += 1
    print("exclusive", dict(sorted(groups.items())),
          "external_only_lost", sum(ascii_rows[n] for n in lost if evidence[n] == {"external"}))
    print("exclusive_keys", dict(sorted(keys.items())))
    glob = {n.lower(): t for n, s, t, _ in rows if s is None}
    print("local_with_different_global", Counter(category(n) for n, s, _ in ref
          if s is not None and n.lower() in glob and glob[n.lower()] != "#REF!"))
    matches = [n for n, _, _ in ref if n.lower() in bare]
    print("bare_matches", dict(Counter(map(category, matches))),
          "bare_keys", dict(Counter(category(n) for n in {v.lower() for v in matches})),
          "removed_bare_keys", len(remove & bare))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--root", type=Path, default=RUNS / "dead-v2")
    root = parser.parse_args().root
    with Path("docs/archive/measurements/dead-names/before.csv").open(encoding="utf-8-sig") as f:
        for row in csv.DictReader(f):
            name = row["file"]
            if not name.endswith(".xlsx"):
                continue
            paths = Path("sample") / name, root / "before" / name
            for path, field in zip(paths, ("sample_sha256", "output_sha256")):
                with path.open("rb") as stream:
                    assert hashlib.file_digest(stream, "sha256").hexdigest() == row[field], path
            print(name, flush=True)
            with ZipFile(paths[0]) as src, ZipFile(paths[1]) as dst:
                audit(src, dst)
