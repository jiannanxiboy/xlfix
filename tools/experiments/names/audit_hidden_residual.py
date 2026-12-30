"""Counterfactual audit for trusted local XLSX fixtures. Writes aggregates only."""
import argparse
import csv
import itertools
import re
import sys
import xml.etree.ElementTree as ET
from collections import Counter, defaultdict
from pathlib import Path
from zipfile import ZipFile

sys.dont_write_bytecode = True
from audit_hidden_text import LITERAL, WB, decode, documents, literals
from check_unused_engine import WORD, scan
from check_unused_names import DEFINITION, packed_parts

NUMBERED = re.compile(r"([A-Za-z]*)(0|[1-9][0-9]*)([A-Za-z]*)")
SHORT = re.compile(r"[A-Za-z][0-9]+")
PATH = re.compile(r"(?:[A-Za-z]:[\\/]|\\\\|[A-Za-z][A-Za-z0-9+.-]*://)\S.*")
ADDRESS = re.compile(r"(?:.+!)?\$[A-Za-z]{1,3}\$[1-9]\d*:\$[A-Za-z]{1,3}\$[1-9]\d*")
THRESHOLDS = (1, 2, 3, 4, 5, 6, 7, 8, 9, 12, 16, 32, 64)


def key(e):
    return e.get("name").upper(), e.get("localSheetId")


def declarations(data):
    return ET.fromstring(data).findall(".//{*}definedName")


def formula_words(items, pool):
    # Distinguish unquoted operands in the fixture declarations from
    # strings, array constants and calls to built-in functions.
    result = set()
    for e in items:
        value = (e.text or "").strip()
        if LITERAL.fullmatch(value) or re.fullmatch(r"\{.*\}", value, re.S):
            continue
        expr = re.sub(r'''"(?:[^"]|"")*"|'(?:[^']|'')*'!''', " ", value)
        for m in WORD.finditer(expr):
            word = m[0].upper()
            if word in pool and expr[m.end():m.end()+1] not in ("!", "("):
                result.add(word)
    return result


def runs(series):
    sizes = {}
    for members in series.values():
        for _, run in itertools.groupby(enumerate(sorted(members)), lambda p: p[1] - p[0]):
            nums = [number for _, number in run]
            for num in nums:
                for k in members[num]:
                    sizes[k] = len(nums)
    return sizes


def other_text(value):
    tagged = re.fullmatch(r"[A-Za-z]+_([A-Za-z0-9+/]*={0,2})", value)
    if tagged and not tagged[1]:
        return "empty_field"
    if tagged and decode(tagged[1]):
        return "encoded_field"
    if re.fullmatch(r"[0-9]{1,4}[/.-][0-9]{1,2}[/.-][0-9]{1,4}", value):
        return "date_shape"
    if value.isdigit():
        return "digits"
    if value.isalnum():
        return "alphanumeric"
    return "other_text"


def hidden(path):
    return {(name.upper(), scope): value for scope, rows in literals(path).items()
            for name, hide, value in rows if hide}


def check_pair(old, trial, diff):
    with ZipFile(old) as a, ZipFile(trial) as b:
        assert a.namelist() == b.namelist() and packed_parts(old, a) == packed_parts(trial, b)
        source = a.read(WB)
        seq = iter(declarations(source))
        assert DEFINITION.sub(lambda m: b"" if key(next(seq)) in diff else m[0], source) == b.read(WB)
        assert next(seq, None) is None


def classify(path, old, trial, hits):
    with ZipFile(path) as z, ZipFile(old) as w:
        src, kept = declarations(z.read(WB)), declarations(w.read(WB))
    groups = defaultdict(list)
    for e in src:
        groups[key(e)[0]].append(e)
    rows = hidden(path)
    residual = hidden(old)
    test = hidden(trial)
    assert test.items() <= residual.items() <= rows.items()
    operands = formula_words(src, hits)
    live = formula_words(kept, hits)
    config = set()
    outputs = [literals(old), literals(trial)]
    for scope, texts in literals(path).items():
        docs, _ = documents([v for n, h, v in texts])
        for indices, _ in docs:
            config.update((texts[j][0].upper(), scope) for j in indices)
        for output in outputs:
            following, _ = documents([v for _, _, v in output.get(scope, [])])
            assert Counter(v for _, v in docs) == Counter(v for _, v in following)
    eligible = defaultdict(lambda: defaultdict(list))
    relaxed = defaultdict(lambda: defaultdict(list))
    reason = {}
    for k, value in rows.items():
        n, scope = k
        g = groups[n]
        if k in config:
            reason[k] = "document"
        elif len(g) != 1:
            reason[k] = "same_value" if len({e.text for e in g}) == 1 else "different_values"
        elif n in live:
            reason[k] = "operand"
        elif n in operands:
            reason[k] = "prior_operand"
        elif n in hits:
            reason[k] = "self_text" if value.upper() == n else "other_mention"
        elif not re.fullmatch(r"(?:[^\W\d]|\\)[\w.\\]+", g[0].get("name")) or set(g[0].attrib) - {"name","hidden","localSheetId"}:
            reason[k] = "syntax_or_attributes"
        elif (m := NUMBERED.fullmatch(value)) and (m[1] or m[3]) and len(m[2]) <= 20 and int(m[2]) < 2**64:
            group = (scope, m[1], m[3])
            relaxed[group][int(m[2])].append(k)
            if decode(value) is not None:
                reason[k] = "possible_base64"
            else:
                eligible[group][int(m[2])].append(k)
                reason[k] = "below_eight"
        elif PATH.fullmatch(value):
            reason[k] = "path"
        elif ADDRESS.fullmatch(value):
            reason[k] = "range_text"
        elif not value:
            reason[k] = "empty"
        else:
            reason[k] = other_text(value)
    sizes = runs(eligible)
    more = runs(relaxed)
    assert rows.keys() - residual.keys() == {k for k,r in sizes.items() if r >= 8}, path
    assert rows.keys() - test.keys() == sizes.keys(), path
    check_pair(old, trial, residual.keys() - test.keys())
    for k in residual.keys() - test.keys():
        if sizes[k] == 1:
            reason[k] = "isolated"
    counts = Counter((reason[k], 'short' if SHORT.fullmatch(v) else 'other') for k,v in residual.items())
    sensitivity = []
    for limit in THRESHOLDS:
        gone = {k for k,r in sizes.items() if r >= limit}
        delta = gone & residual.keys()
        extra = {k for k, r in more.items() if r >= limit} - gone
        sensitivity.append((limit, len(gone), len(gone)-(len(rows)-len(residual)),
                            sum(not SHORT.fullmatch(rows[k]) for k in delta),
                            len(gone) + len(extra), len(extra - sizes.keys()), len(extra & sizes.keys())))
    return counts, sensitivity


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--root", type=Path, required=True, help="before and after contain threshold 8 and 1 outputs")
    args = parser.parse_args()
    with (args.root / "reasons.csv").open("w", newline="") as a, (args.root / "sensitivity.csv").open("w", newline="") as b:
        reasons, sensitivity = csv.writer(a, lineterminator="\n"), csv.writer(b, lineterminator="\n")
        reasons.writerow(["sample","reason","short","other","total"])
        sensitivity.writerow(["sample","min_distinct","deleted","change_vs_8","additional_non_short",
                              "deleted_if_base64_allowed", "base64_added", "bridged_non_base64"])
        for path in sorted(Path("sample").glob("workbook*.xlsx"), key=lambda p:int(p.stem[8:])):
            pool = {k[0] for k in hidden(path)}
            if not pool:
                continue
            i = int(path.stem[8:])
            with ZipFile(path) as z:
                hits = scan(z, pool, ET.fromstring(z.read(WB)), {}, Counter(), token=WORD)
            c, s = classify(path, args.root/"before"/path.name, args.root/"after"/path.name, hits)
            for reason in sorted({k[0] for k in c}):
                x, y = c[reason, "short"], c[reason, "other"]
                reasons.writerow([i, reason, x, y, x+y])
            sensitivity.writerows((i,*row) for row in s)
            print(i, c.total(), flush=True)


if __name__ == "__main__":
    main()
