"""Check isolated runs and summarize Open times. All comparisons stay within a batch."""
import argparse
from collections import Counter, defaultdict
import csv
import hashlib
from math import isfinite
from pathlib import Path
import re
from statistics import median
import xml.etree.ElementTree as ET
from zipfile import ZipFile

from inventory import DEFAULT, FOCUS, digest, locations, write_csv
from probes import FORMAT, HEIGHT, MASKS, PLAIN, STYLES
from rows import BOUNDARIES, GROUPS5, SEGMENT, expand_columns

SHEETS = {8: 18, 11: 48, 13: 16, 14: 18, 15: 12}


def read_csv(file):
    with file.open(encoding="utf-8-sig", newline="") as f:
        return list(csv.DictReader(f))


def read_batch(root, batch):
    def key(r):
        return r["sample"], r["group"], r["round"]
    path = root / f"{batch}-ambient.csv"
    ambient = {key(r): r["other_cpu_ms"] for r in read_csv(path)} if path.exists() else {}
    return [dict(batch=batch, **r, other_cpu_ms=ambient.get(key(r), ""))
            for r in read_csv(root / f"{batch}.csv")]


def cpu_metrics(points):
    """At sampled instants only. Flat process CPU is not a thread wait diagnosis."""
    if len(points) < 2:
        raise ValueError("Short CPU trace")
    flat = start = 0
    for j in range(1, len(points)):
        t, cpu = points[j]
        prev, pcpu = points[j-1]
        if t <= prev or cpu < pcpu:
            raise ValueError("Non-monotonic trace")
        if pcpu != cpu:
            start = j
        flat = max(flat, t - points[start][0])
    return dict(points=len(points), longest_flat_ms=flat, trace_end_ms=points[-1][0],
                cpu_end_ms=points[-1][1], samples=" ".join(f"{a}/{b}" for a, b in points))


def archive_cpu(root, timings, target):
    data = []
    for r in timings:
        path = root / (r["batch"] + "-trace")
        if not path.is_dir():
            continue
        name = "{sample}-{group}-{round}.csv".format(**r)
        points = [(int(p["elapsed_ms"]), int(p["cpu_ms"])) for p in read_csv(path / name)]
        data.append({k: r[k] for k in ("batch", "sample", "group", "round")} | cpu_metrics(points))
    if data:
        write_csv(target / "cpu.csv", data)


def archive_columns(root, changes, target):
    """Keep only counts and hashes. Identical hashes cover all 16,384 column settings or all row XML."""
    columns = []
    for r in changes:
        if r["sample"] != "15" or r["group"] not in GROUPS5 | {"PACK"}:
            continue
        with ZipFile(root / r["group"] / "workbook15.xlsx") as z:
            xml = z.read("xl/worksheets/sheet5.xml")
        attrs = expand_columns(xml)
        cells = xml.split(b"<sheetData>", 1)[1].split(b"</sheetData>", 1)[0]
        segments = list(SEGMENT.finditer(xml))
        columns.append(dict(sample=15, sheet=5, group=r["group"], segments=len(segments),
                            last_start=int(segments[-1][1]), singles=sum(m[1] == m[2] for m in segments),
                            hidden=sum(b' hidden="1"' in a for a in attrs), rows=cells.count(b"<row "),
                            cells=cells.count(b"<c "), expanded_sha256=hashlib.sha256(b"\n".join(attrs)).hexdigest(),
                            sheetdata_sha256=hashlib.sha256(cells).hexdigest()))
    if columns:
        write_csv(target / "columns.csv", sorted(columns, key=lambda x: x["group"]))


def archive_formats(root, changes, target):
    """Count explicit cell styles and verify that XF probes left every sheet unchanged."""
    inventory = []
    groups = FORMAT | HEIGHT | set(PLAIN) | {"PACK", "ONLY34", "PLAIN34", "META34", "SHELL34"}
    cache = {}
    with ZipFile(root / "inputs/workbook11.xlsx") as original:
        source = original.read(STYLES)
        origin = ET.fromstring(source).find("{*}cellXfs")
        wrapped = {i for i, x in enumerate(origin) if x.find('{*}alignment[@wrapText="1"]') is not None}
    for item in changes:
        group = item["group"]
        if item["sample"] != "11" or group not in groups:
            continue
        with ZipFile(root / group / "workbook11.xlsx") as z:
            style = z.read(STYLES)
            xml = ET.fromstring(style)
            xfs = xml.find("{*}cellXfs")
            aligns = xfs.findall("{*}xf/{*}alignment")
            removed = wrapped - {i for i, x in enumerate(xfs) if x.find('{*}alignment[@wrapText="1"]') is not None}
            changed = sum(a != b for a, b in zip(source, style)) if len(source) == len(style) else ""
            affected = []
            used = Counter()
            fixed = stored = 0
            sheets = hashlib.sha256()
            for i in range(1, 49):
                data = z.read(f"xl/worksheets/sheet{i}.xml")
                fingerprint = hashlib.sha256(data).digest()
                sheets.update(fingerprint)
                if fingerprint not in cache:
                    ids = Counter(int(m[1]) for m in re.finditer(rb'<c [^>]*? s="(\d+)"', data))
                    manual = len(re.findall(rb'<row [^>]* customHeight="1"', data))
                    declared = len(re.findall(rb'<row [^>]* ht="', data))
                    cache[fingerprint] = ids, manual, declared
                ids, manual, declared = cache[fingerprint]
                if removed.intersection(ids):
                    affected.append(i)
                used.update(ids)
                fixed += manual
                stored += declared
                del data
            inventory.append(dict(sample=11, group=group, declared=xfs.get("count"), formats=len(xfs),
                                  fonts=len(xml.find("{*}fonts")), align=len(aligns),
                                  wrap=sum(x.get("wrapText") == "1" for x in aligns),
                                  shrink=sum(x.get("shrinkToFit") == "1" for x in aligns),
                                  styled_cells=used.total(), distinct_ids=len(used),
                                  style_bytes=len(style), changed_offsets=changed,
                                  wrap_off_cells=sum(used[idx] for idx in removed),
                                  wrap_off_sheets=" ".join(map(str, affected)),
                                  fixed_rows=fixed, stored_height_rows=stored,
                                  styled_wrap=sum(n for k, n in used.items()
                                                  if xfs[k].find('{*}alignment[@wrapText="1"]') is not None),
                                  styled_shrink=sum(n for k, n in used.items()
                                                    if xfs[k].find('{*}alignment[@shrinkToFit="1"]') is not None),
                                  style_sha256=hashlib.sha256(style).hexdigest(), sheets_sha256=sheets.hexdigest()))
    if inventory:
        write_csv(target / "formats.csv", sorted(inventory, key=lambda row: row["group"]))


def validate_sidecars(path):
    if (path / "formats.csv").exists():
        records = {r["group"]: r for r in read_csv(path / "formats.csv")}
        if "PACK" in records:
            for group, row in records.items():
                field = "sheets_sha256" if group in FORMAT else "style_sha256"
                if row[field] != records["PACK"][field]:
                    raise ValueError(f"Changed {field} for {group}")
                if group in MASKS | {"NOWRAP"} and (
                        int(row["changed_offsets"]) != int(records["PACK"]["wrap"]) - int(row["wrap"])
                        or int(row["wrap_off_cells"]) != int(records["PACK"]["styled_wrap"]) - int(row["styled_wrap"])):
                    raise ValueError(f"Wrap flag count differs for {group}")
            for group, expected in {"PIN34": (2057, 738), "PIN32": (1894, 639), "PINREST": (163, 99),
                                    "STORED34": (1319, 0), "ADDHT34": (0, 738)}.items():
                if group in records:
                    diff = tuple(int(records[group][k]) - int(records["PACK"][k])
                                 for k in ("fixed_rows", "stored_height_rows"))
                    if diff != expected:
                        raise ValueError(f"Row height counts differ for {group}")
        for group in ("PLAIN34", "PLAINALL"):
            if group in records and records[group]["styled_cells"] != "0":
                raise ValueError(f"Unexpected explicit cell styles in {group}")
    if (path / "locations.csv").exists():
        index = {(int(r["sample"]), int(r["sheet"])): r for r in read_csv(path / "sheets.csv")}
        totals = defaultdict(int)
        for row in read_csv(path / "locations.csv"):
            key = int(row["sample"]), int(row["sheet"])
            first, last, runs, count = (int(row[k]) for k in ("first", "last", "runs", "count"))
            if (row["family"] not in FOCUS[key] or not 1 <= first <= last <= 1048576
                    or not 1 <= runs <= count or count + runs - 1 > last - first + 1):
                raise ValueError("Invalid formula location")
            totals[key, row["family"]] += count
        for key, kinds in FOCUS.items():
            for kind in kinds:
                if totals[key, kind] != int(index[key][kind]):
                    raise ValueError(f"Formula locations do not match {key} {kind}")
    if (path / "rebuild.csv").exists():
        outputs = {r["sample"]: r["sha256"] for r in read_csv(path / "changes.csv")
                   if r["group"] == "CURRENT"}
        checks = defaultdict(list)
        for r in read_csv(path / "rebuild.csv"):
            checks[r["exe_sha256"]].append(r)
        for rows in checks.values():
            if (len(rows) != len(outputs) or
                    {r["sample"]: r["output_sha256"] for r in rows} != outputs or
                    any(r["diff_published_parts"] != "0" or r["matches_current"] != "1" for r in rows)):
                raise ValueError("Rebuild does not match the tested release")
    if (path / "columns.csv").exists():
        groups = {r["group"]: r for r in read_csv(path / "columns.csv")}
        pairs = [("PACK", "SPLIT5"), ("TAIL5", "SPLITTAIL5"), ("COLS5", "FLAT5")]
        pairs.extend(("BOTH5" if g == "LASTTAIL5" else "COLS5", g) for g in BOUNDARIES)
        for a, b in pairs:
            if a in groups and b in groups:
                left, right = groups[a], groups[b]
                if (left["expanded_sha256"] != right["expanded_sha256"]
                        or left["sheetdata_sha256"] != right["sheetdata_sha256"]
                        or left["segments"] == right["segments"]):
                    raise ValueError(f"Column controls do not match: {a} and {b}")
    if (path / "cpu.csv").exists():
        for r in read_csv(path / "cpu.csv"):
            points = [tuple(map(int, item.split("/"))) for item in r["samples"].split()]
            if any(str(v) != r[k] for k, v in cpu_metrics(points).items()):
                raise ValueError("CPU metrics do not match the samples")
    if (path / "formulas.csv").exists():
        counts = {(r["sample"], r["sheet"]): r["formulas"] for r in read_csv(path / "sheets.csv")}
        for r in read_csv(path / "formulas.csv"):
            if counts[r["sample"], r["sheet"]] != r["formulas"]:
                raise ValueError("Formula counts do not match")


def summarize(timings):
    if not timings:
        raise ValueError("No timings")
    groups = defaultdict(dict)
    for r in timings:
        sample = int(r["sample"])
        group = r["group"]
        key = (r["batch"], sample, group)
        i = int(r["round"])
        auto = group == "AUTO" or group.startswith("WARM_")
        expected = -4135 if group == "MANUAL" or (sample == 13 and not auto) else -4105
        idle = not int(r["other_excel"]) or (r.get("other_cpu_ms") and
                                              0 <= float(r["other_cpu_ms"]) <= float(r["open_ms"]) * 0.05)
        if (i in groups[key] or int(r["sheets"]) != SHEETS[sample] or r["read_only"] != "True"
                or not idle or int(r["mode"]) != expected
                or r["saved"] != "True" or not 0 < float(r["open_ms"]) < float("inf")
                or (int(r["state"]) != 0 and not (group == "MANUAL" and r["state"] == "2"))):
            raise ValueError(f"Check run {key} round {i}")
        for step in ("dirty", "full"):
            t = r[step + "_ms"]
            if ((t and (not isfinite(float(t)) or float(t) < 0)) or
                    r[step + "_state"] != ("0" if t else "")):
                raise ValueError(f"Check {step} calculation {key} round {i}")
        groups[key][i] = r
    rows = []
    for (batch, sample, group), runs in sorted(groups.items()):
        idx = set(runs)
        if len(idx) < 3 or idx != set(range(1, max(idx) + 1)):
            raise ValueError(f"Incomplete batch: {batch} {sample} {group}")
        def series(column):
            return [float(v[column]) for v in runs.values() if v[column]]
        ms = series("open_ms")
        entry = dict(batch=batch, sample=sample, group=group, n=len(ms),
                     median_ms=median(ms), min_ms=min(ms), max_ms=max(ms),
                     cpu_ms=median(series("cpu_ms")), private_mib=median(series("private_mib")))
        for field in ("dirty_ms", "full_ms"):
            values = series(field)
            if len(values) not in (0, len(ms)):
                raise ValueError(f"Missing {field} in {batch} {sample} {group}")
            entry[field] = median(values) if values else ""
        rows.append(entry)
    return rows


def paired(timings):
    """Use matching round numbers. Positive differences mean the second group took less time."""
    batches = defaultdict(lambda: defaultdict(dict))
    for t in timings:
        batches[t["batch"], int(t["sample"])][t["group"]][int(t["round"])] = float(t["open_ms"])
    rows = []
    for (batch, sample), groups in sorted(batches.items()):
        comparisons = {
            "PUBLISHED": ["BASE"], "AUTO": ["MANUAL"],
            "CURRENT": ["BOTH", "DEAD", "UNUSED", "WARM_CURRENT"],
            "BOTH": ["WARM_BOTH"], "WARM_CURRENT": ["WARM_BOTH", "WARM_DEAD", "WARM_UNUSED"],
            "NOCHAIN": ["NO3", "NO10", "NO15", "NO10_15", "CACHE"],
            "CACHE": ["REST", "REST10", "REST15", "REST12", "REST34", "ONLY12", "EMPTY"],
            "NOOTHER": ["OTHER34"], "OTHER34": ["REST34"],
            "ONLY34": ["EMPTY", "ROW34", "BLANK34", "ONE34", "ROWS34", "PLAIN34", "META34"],
            "ROW34": ["EMPTY"], "BLANK34": ["EMPTY"], "ONE34": ["EMPTY"],
            "ROWS34": ["EMPTY"], "PLAIN34": ["EMPTY"], "META34": ["META", "SHELL34"],
            "SHELL34": ["SHELL"],
            "NOSHRINK": ["WRAP11"], "NOWRAP": ["WRAP11", "TRIMWRAP"],
            "XF32": ["NOWRAP"], "EXCEPT32": ["NOWRAP"], "XFOTHER": ["NOWRAP"],
            "ADDHT34": ["PIN34"], "STORED34": ["PIN34"],
            "ONLY12": ["EMPTY"], "NO12_37": ["EMPTY12_37"],
            "ONLYPAIR": ["EMPTY"], "EMPTY12_37": ["EMPTY"],
            "EMPTY": ["META"], "META": ["SHELL"],
            "WARM_CACHE": ["WARM_EMPTY"], "WARM_EMPTY": ["WARM_META"], "WARM_META": ["WARM_SHELL"],
            "NO12": ["EMPTY12"], "NO37": ["EMPTY37"], "CELLS20": ["ROWS20"],
            "BARE5": ["TAIL5"], "COLS5": ["BOTH5"], "TAIL5": ["BOTH5", "SPLITTAIL5"],
            "FLAT5": ["COLS5"], "SPLIT5": ["SPLITTAIL5"],
            "LAST5": ["FIRST5", "MID5", "COLS5", "LASTTAIL5", "DENSE5", "EVEN5"],
            "MID5": ["FIRST5"], "EVEN5": ["DENSE5"], "LASTTAIL5": ["BOTH5"],
            "TRIM": ["TRIMSLIM", "TRIMWRAP"], "SLIM": ["TRIMSLIM"],
            "WARM_TRIM": ["WARM_TRIMSLIM", "WARM_TRIMWRAP"], "WARM_SLIM": ["WARM_TRIMSLIM"],
            "WARM_NOWRAP": ["WARM_TRIMWRAP"],
            "PACK": sorted(set(groups) - {"CURRENT", "DEAD", "UNUSED", "BOTH", "PACK"}
                           - {g for g in groups if g.startswith("WARM_")}),
            "WARM_PACK": ["WARM_TRIM", "WARM_SLIM", "WARM_TRIMSLIM", "WARM_CACHE", "WARM_NOWRAP", "WARM_TRIMWRAP"],
        }
        for a, variants in comparisons.items():
            for b in variants:
                if a not in groups or b not in groups:
                    continue
                left, right = groups[a], groups[b]
                if left.keys() != right.keys():
                    raise ValueError(f"Different rounds for {a} and {b}")
                diffs = [round(left[n] - right[n], 2) for n in sorted(left)]
                rows.append(dict(batch=batch, sample=sample, control=a, variant=b, n=len(diffs),
                                 faster=sum(d > 0 for d in diffs),
                                 difference_ms=round(median(left.values()) - median(right.values()), 2),
                                 paired_median_ms=median(diffs), min_ms=min(diffs), max_ms=max(diffs)))
    return rows


def validate(books, sheets, changes, timings, root=None):
    for book in books:
        sample = book["sample"]
        parts = [s for s in sheets if s["sample"] == sample]
        if [int(s["sheet"]) for s in parts] != list(range(1, SHEETS[int(sample)]+1)):
            raise ValueError(f"Worksheet order: {sample}")
        for k in ("rows", "cells", "empty_cells", "formulas", "bodies", "v", "external_text",
                  "external_tokens", "lookup3"):
            if sum(int(s[k]) for s in parts) != int(book[k]):
                raise ValueError(f"Inconsistent {k} in {sample}")
    index = {(r["sample"], r["group"]): r for r in changes}
    if len(index) != len(changes):
        raise ValueError("Duplicate contrasts")
    for r in books:
        index[r["sample"], "inputs"] = r
    for (sample, group), r in index.items():
        if root is None:
            continue
        path = root / group / f"workbook{sample}.xlsx"
        if path.stat().st_size != int(r["bytes"]) or digest(path) != r["sha256"]:
            raise ValueError(f"Changed file: {sample} {group}")
    for r in timings:
        original = r["group"] in ("BASE", "MANUAL", "AUTO", "PUBLISHED")
        group = "inputs" if original else r["group"].removeprefix("WARM_")
        if r["bytes"] != index[r["sample"], group]["bytes"]:
            raise ValueError(f"File size mismatch: {r['sample']} {group}")
    return summarize(timings)


def archive(root, logs, target):
    timings = []
    for log in logs:
        timings.extend(read_batch(root, log))
    books = read_csv(root / "books.csv")
    sheets = read_csv(root / "sheets.csv")
    changes = [r for file in sorted(root.glob("changes-*.csv")) for r in read_csv(file)]
    summary = validate(books, sheets, changes, timings, root)
    comparisons = paired(timings)
    spots = []
    for sample, sheet in FOCUS:
        with ZipFile(root / "inputs" / f"workbook{sample}.xlsx") as z:
            spots.extend(locations(sample, sheet, z.read(f"xl/worksheets/sheet{sheet}.xml")))
    target.mkdir(parents=True, exist_ok=False)
    write_csv(target / "books.csv", books)
    write_csv(target / "sheets.csv", sheets)
    if changes:
        write_csv(target / "changes.csv", sorted(changes, key=lambda r: (int(r["sample"]), r["group"])))
    write_csv(target / "locations.csv", spots)
    write_csv(target / "timings.csv", timings)
    write_csv(target / "summary.csv", summary)
    if comparisons:
        write_csv(target / "pairs.csv", comparisons)
    archive_cpu(root, timings, target)
    archive_columns(root, changes, target)
    archive_formats(root, changes, target)
    rebuilt = []
    for other in (root / "rebuild", root / "verification"):
        if not (other / "check.csv").exists():
            continue
        exe = digest(other / "xlfix.exe")
        for item in read_csv(other / "check.csv"):
            name = f"workbook{item['sample']}.xlsx"
            if (item["exe_sha256"] != exe or item["output_sha256"] != digest(other / name)
                    or item["source_sha256"] != digest(Path("sample") / name)):
                raise ValueError(f"Rebuild verification failed for {name}")
            rebuilt.append(item)
    if rebuilt:
        write_csv(target / "rebuild.csv", rebuilt)
    for kind in ("layout", "heights", "errors", "formulas", "overlap"):
        rows = []
        for log in logs:
            path = root / f"{log}-{kind}.csv"
            if path.exists():
                rows.extend(dict(batch=log, **r) for r in read_csv(path))
        if rows:
            write_csv(target / f"{kind}.csv", rows)
    validate_sidecars(target)
    print(f"Archived {len(timings)} trials in {len(summary)} groups")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--root", type=Path, default=DEFAULT)
    parser.add_argument("--logs", nargs="+", help="batch names without .csv")
    parser.add_argument("--target", type=Path, help="new directory for the anonymized archive")
    parser.add_argument("--check", type=Path, help="verify an existing archive without private inputs")
    args = parser.parse_args()
    if args.check:
        validate_sidecars(args.check)
        changes = args.check / "changes.csv"
        timings = read_csv(args.check / "timings.csv")
        rows = validate(read_csv(args.check / "books.csv"), read_csv(args.check / "sheets.csv"),
                        read_csv(changes) if changes.exists() else [], timings)
        if [{k: str(v) for k, v in r.items()} for r in rows] != read_csv(args.check / "summary.csv"):
            raise ValueError("Summary does not match the raw timings")
        pairs = paired(timings)
        if pairs and [{k: str(v) for k, v in r.items()} for r in pairs] != read_csv(args.check / "pairs.csv"):
            raise ValueError("Paired differences do not match")
        print(f"Verified {len(rows)} groups")
    elif args.logs and args.target:
        archive(args.root, args.logs, args.target)
    else:
        parser.error("Specify --check or supply both --logs and --target")
