"""Repeat the bounded-memory blank-style test on the tall sample."""
import csv
import json
from pathlib import Path
import sys
from tempfile import TemporaryDirectory
from zipfile import ZipFile

from check_blanks import check_sheet
from check_large import EXE, MIB, limited
from check_links import check_book
from refresh import digest


SRC = Path("sample/workbook15.xlsx")
SHEETS = {"xl/worksheets/sheet5.xml": 15717451, "xl/worksheets/sheet12.xml": 2089044}
LINKS = {"xl/externalLinks/externalLink29.xml": 539, "xl/externalLinks/externalLink42.xml": 551}


def compare(path):
    removed, cells = check_book(SRC, path)
    assert removed == LINKS and cells == 5, (removed, cells)
    with ZipFile(path) as out, ZipFile(SRC) as src:
        assert out.namelist() == src.namelist()
        for part in out.namelist():
            if part in SHEETS:
                with src.open(part) as before, out.open(part) as after:
                    assert check_sheet(before, after, int(part.split("/sheet")[-1][:-4])) == SHEETS[part]
            elif part not in LINKS:
                assert out.getinfo(part).CRC == src.getinfo(part).CRC
                assert out.getinfo(part).file_size == src.getinfo(part).file_size


def check():
    log = csv.writer(sys.stdout, lineterminator="\n")
    log.writerow(["round", "mode", "wall_ms", "peak_commit_MiB", "gap_ms", "gap_stage",
                  "diagnosed_ms", "output_bytes", "sha256"])
    with TemporaryDirectory(dir="target") as folder:
        out = Path(folder) / "result.xlsx"
        plan = Path(folder) / "plan.json"
        raw, _, _, _ = limited([EXE, "plan", SRC, "optimize"])
        plan.write_bytes(raw)
        actions = json.loads(raw)["actions"]
        assert [(a["rule"], a["object"], a["count"]) for a in actions] == [
            ("blank-styles", part, count) for part, count in SHEETS.items()
        ] + [("compact-links", part, count) for part, count in LINKS.items()]
        planned = set(SHEETS)
        expected = None
        source = digest(SRC)
        for i in range(1, 6):
            for mode in ("repair", "apply", "optimize"):
                cmd = ([EXE, "apply", SRC, plan, out] if mode == "apply" else
                       [EXE, mode, SRC, out])
                result, events, elapsed, peak = limited(cmd)
                events = [json.loads(line) for line in events.splitlines()]
                assert events[-1]["stage"] == "done"
                assert all(0 <= e["completed"] <= e["total"] for e in events)
                diagnosed = next(e["elapsed_ms"] for e in events if e["stage"] == "diagnosed")
                gap, stage = max((b["elapsed_ms"] - a["elapsed_ms"], b["stage"])
                                 for a, b in zip(events, events[1:]))
                sha = digest(out)
                if mode == "repair":
                    assert sha == source and json.loads(result)["actions"] == []
                    assert not any(e["stage"].startswith("blank-") for e in events)
                else:
                    assert json.loads(result) == json.loads(raw)
                    if expected is None:
                        compare(out)
                        expected = sha
                    assert sha == expected
                    assert sum(e["stage"] == "reuse-blanks" for e in events) == 2
                    for key in ("blank-scan", "blank-plan", "blank-refs"):
                        objects = {e["object"] for e in events if e["stage"] == key}
                        assert planned <= objects
                        if key == "blank-plan":
                            assert objects == planned
                        for obj in objects:
                            seq = [e for e in events if e["stage"] == key and e["object"] == obj]
                            # A single matching XF can occur even on a short sheet.
                            assert seq[-1]["completed"] == seq[-1]["total"] > 0
                            assert all(a["completed"] < b["completed"] for a, b in zip(seq, seq[1:]))
                log.writerow([i, mode, round(1000*elapsed, 2), round(peak/MIB, 2), gap,
                              stage, diagnosed, out.stat().st_size, sha])
                out.unlink()


if __name__ == "__main__":
    check()
