"""Summarize the local Excel experiment without exporting workbook contents."""
import os
import csv
from pathlib import Path
import re
from statistics import median
from zipfile import ZipFile

RUNS = Path(os.environ.get("XLFIX_RUNS") or ".local/runs")

ROOT = RUNS / "phase9"
SHEET = "xl/worksheets/sheet5.xml"
TRIP = ROOT / "roundtrip"


def table(p):
    with p.open(encoding="utf-8-sig", newline="") as f:
        return list(csv.DictReader(f))


def bounds(a):
    if ":" in a:
        return "range"
    x, y = re.fullmatch(r"([A-Z]+)([0-9]+)", a).groups()
    if int(y) < 868:
        return "head"
    if int(y) > 64690:
        return "below"
    if len(x) > 2 or len(x) == 2 and x > "IS":
        return "right"
    return "inside"


def sheet_stats(path):
    with ZipFile(path) as z:
        data = z.read(SHEET)
        dim = re.search(rb'<dimension ref="([\w:]+)"', data)[1].decode()
        # Compare the existing populated cells by address. Excel can renumber
        # styles and rewrite shared formulas on save, so compare like stages.
        head = data[:6 << 20].split(b'<row r="868"')[0].split(b'</sheetData>')[0]
        payload = re.findall(rb'<c r="([A-Z]+\d+)"[^>]*(?<!/)>(.*?)</c>', head)
        assert len(payload) == len(dict(payload)) == 136
        return dict(payload), (dim, data.count(b"<c "), data.count(b"<v>"), data.count(b"<f>") +
                data.count(b"<f "), len(data), z.getinfo(SHEET).compress_size)


times = table(ROOT / "open.csv")
summaries = table(TRIP / "summary.csv")
raw = table(TRIP / "format.csv")
groups = [row["group"] for row in summaries]
obs = {(r["group"], r["phase"], r["address"]): r for r in raw}
assert len(obs) == len(raw)
fields = list(raw[0])[3:]
with (ROOT / "comparison.csv").open("w", newline="") as file:
    w = csv.writer(file, lineterminator="\n")
    w.writerow(["group", "phase", "region", "address", "diff_vs_base", "font_size",
                "horizontal", "vertical"])
    for g in groups:
        for (k, phase, a), b in obs.items():
            if k != "BASE":
                continue
            r = obs[g, phase, a]
            diff = [f for f in fields if r[f] != b[f]]
            w.writerow([g, phase, bounds(a), a, "|".join(diff), r["size"],
                        r["horizontal"], r["vertical"]])
reference = {}
with (ROOT / "structure.csv").open("w", newline="") as file:
    w = csv.writer(file, lineterminator="\n")
    w.writerow(["group", "stage", "file_bytes", "dimension", "cells", "values",
                "formulas", "sheet_bytes", "deflated_bytes"])
    for g in dict.fromkeys(t["group"] for t in times):
        ms = [int(t["open_ms"]) for t in times if t["group"] == g]
        print(g, len(ms), median(ms))
        files = {"test": ROOT / "probes" / (g + ".xlsx")}
        if g in groups:
            files.update(clean=TRIP / ("clean-" + g + ".xlsx"), input=TRIP / (g + ".xlsx"))
        for label, path in files.items():
            payload, stats = sheet_stats(path)
            if g == "BASE":
                reference[label] = payload
            assert payload == reference["clean" if label == "input" else label]
            assert stats[2:4] == ((146 if label == "input" else 136), 17)
            w.writerow([g, label, path.stat().st_size, *stats])
