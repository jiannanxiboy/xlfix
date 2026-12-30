"""Count error types and direct references from stored cells; never log business data."""
import os
from collections import Counter
from pathlib import Path
from zipfile import ZipFile
import csv
import re

RUNS = Path(os.environ.get("XLFIX_RUNS") or ".local/runs")

p = RUNS / "phase11"
pattern = re.compile(rb'<c r="[A-Z]+\d+"[^>]* t="e">(?:<f(?: [^>]*)?(?<!/)>([^<]*)</f>|(<f[^>]*/>))?<v>([^<]+)</v></c>')
with ZipFile("sample/workbook13.xlsx") as z, (p/"errors.csv").open("w",newline="") as log:
    w = csv.writer(log,lineterminator="\n")
    w.writerow(["sheet","type","cached_error","count"])
    for i in range(1,17):
        data = z.read(f"xl/worksheets/sheet{i}.xml")
        counts = Counter()
        for m in pattern.finditer(data):
            code = m[3].decode("ascii")
            assert code.startswith('#') and len(code)<20
            kind = "constant"
            if m[1] is not None or m[2]:
                kind = "other_formula"
                if m[1] and re.match(rb'VLOOKUP\([^,]+,\[3\]', m[1]):
                    kind = "direct_lookup_3"
            counts[kind,code] += 1
        assert sum(counts.values()) == data.count(b' t="e"')
        for (kind, code), count in sorted(counts.items()):
            w.writerow([i,kind,code,count])
        del data
