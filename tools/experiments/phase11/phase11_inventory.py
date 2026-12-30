"""Developer-only inventory. Export counts, never sheet names, formulas or values."""
import os
from collections import Counter
from pathlib import Path
from zipfile import ZipFile
import csv
import re
import xml.etree.ElementTree as ET

RUNS = Path(os.environ.get("XLFIX_RUNS") or ".local/runs")

root = RUNS / "phase11"
root.mkdir(parents=True, exist_ok=True)
with ZipFile("sample/workbook13.xlsx") as z, (root / "sheets.csv").open("w", newline="") as log:
    w = csv.writer(log, lineterminator="\n")
    w.writerow(["sheet","xml_bytes","compressed","rows","cells","values","string_refs","blanks",
                "formulas","external_text","vlookup","sumifs","whole_col_lookup","error_cells",
                "styled","xf_distinct","chain","sumifs_calls","sumifs_whole_col"])
    wb = ET.fromstring(z.read("xl/workbook.xml"))
    ids = [int(e.get("sheetId")) for e in wb.find("{*}sheets")]
    chain = z.read("xl/calcChain.xml")
    hits = Counter()
    current = None
    for item in re.finditer(rb'<c [^>]*>', chain):
        key = re.search(rb' i="(\d+)"', item[0])
        if key:
            current = int(key[1])
        hits[current] += 1
    del chain
    for i in range(1, 17):
        f = "xl/worksheets/sheet%d.xml" % i
        info = z.getinfo(f)
        data = z.read(f)
        n = ext = look = sums = whole = calls = wide = 0
        for formula in re.finditer(rb'<f(?: [^>]*)?(?<!/)>([^<]*)</f>', data):
            s = formula[1]
            n += 1
            ext += bool(re.search(rb'\[\d+\]', s))
            look += b'VLOOKUP(' in s
            sums += b'SUMIFS(' in s
            calls += s.count(b'SUMIFS(')
            wide += b'SUMIFS(' in s and bool(re.search(rb'!\$?[A-Z]+:\$?[A-Z]+[,)]', s))
            whole += b'VLOOKUP(' in s and bool(re.search(rb'!\$?[A-Z]+:\$?[A-Z]+[,)]', s))
        styles = Counter(re.findall(rb'<c r="[A-Z]+\d+" s="(\d+)"', data))
        cells = data.count(b"<c ")
        fc = data.count(b"<f>") + data.count(b"<f ") + data.count(b"<f/>")
        w.writerow([i,info.file_size,info.compress_size,data.count(b"<row "),cells,data.count(b"<v>"),
                    data.count(b' t="s"'),cells-data.count(b"</c>"),fc,ext,look,sums,whole,
                    data.count(b' t="e"'),sum(styles.values()),len(styles),hits[ids[i-1]],calls,wide])
        print(i,fc,n,Counter(re.findall(rb'<f [^>]*?t="(\w+)"', data)),data.count(b' t="str"'),
              data.count(b'<v/>'), data.count(b'<v></v>'),flush=True)
        log.flush()
        del data
