"""Follow up on row heights written by Excel. Run after phase9_prepare.py."""
import os
from pathlib import Path
from zipfile import ZipFile, ZIP_DEFLATED

RUNS = Path(os.environ.get("XLFIX_RUNS") or ".local/runs")

probes = RUNS / "phase9/probes"
sheet = "xl/worksheets/sheet5.xml"
mark = b' s="1065" customFormat="1">'
with ZipFile(probes / "ROW.xlsx") as z:
    xml = z.read(sheet)
    assert xml.count(mark) == 63822
    for name, attrs in (("AUTO", b' ht="14.25"'), ("FIXED", b' ht="14.25" customHeight="1"')):
        out = probes / (name + ".xlsx")
        mod = xml.replace(mark, mark[:-1] + attrs + b">")
        with ZipFile(out, "x", ZIP_DEFLATED, compresslevel=6) as w:
            for part in z.namelist():
                w.writestr(part, mod if part == sheet else z.read(part))
