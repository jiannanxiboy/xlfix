"""Validate the Excel observations separately from the XML regression checks."""
import csv
from pathlib import Path
import re
import unittest


HISTORY = Path(__file__).resolve().parents[2] / "docs/archive/measurements/blank-cleanup"
ARCHIVE = HISTORY.with_name("blank-edges")


def rows(name, folder=ARCHIVE):
    with (folder / name).open(encoding="utf-8-sig", newline="") as stream:
        return list(csv.DictReader(stream))


def address(cell):
    col, row = re.fullmatch(r"([A-Z]+)([1-9][0-9]*)", cell.replace("$", "")).groups()
    x = 0
    for letter in col:
        x = x * 26 + ord(letter) - 64
    return x, int(row)


class BlankStylesTest(unittest.TestCase):
    def test_historical_paired_timings(self):
        files = {r["file"]: r for r in rows("outputs.csv", HISTORY)}
        changed = {name for name, r in files.items() if r["old_sha256"] != r["new_sha256"]}
        measured = set()
        for r in rows("comparison.csv", HISTORY):
            if r["group"] == "default":
                continue
            name = f"workbook{r['sample']}.xlsx"
            self.assertEqual(files[name][r["group"] + "_bytes"], r["bytes"])
            key = (name, r["group"], r["round"])
            self.assertNotIn(key, measured)
            measured.add(key)
        self.assertEqual(measured, {(n, g, i) for n in changed for g in ("old", "new") for i in "123"})

    def test_input_and_retained_formats(self):
        observations = {}
        sheets = {}
        for name, fields in [("sheets.csv", ("sample", "sheet")),
                             ("formats.csv", ("sample", "sheet", "cell", "zone", "phase"))]:
            observations.clear()
            for row in rows(name):
                variant = row.pop("variant")
                key = tuple(row.pop(k) for k in fields)
                self.assertNotIn(key, observations.setdefault(variant, {}))
                observations[variant][key] = row
            source, new = observations["source"], observations["optimized"]
            self.assertEqual(source.keys(), new.keys())
            if name == "sheets.csv":
                self.assertEqual(source, new)
                sheets = source
                continue
            inputs = set()
            for key, expected in source.items():
                book, sheet, cell, zone, phase = key
                self.assertEqual(len(expected), 24)
                if zone != "removed":
                    self.assertEqual(new[key], expected, key)
                if zone == "outside" and phase == "entered":
                    x, y = address(cell)
                    start, end = sheets[book, sheet]["used"].split(":")
                    left, top = address(start)
                    right, bottom = address(end)
                    self.assertFalse(left <= x <= right and top <= y <= bottom, key)
                    self.assertIn((*key[:-1], "before"), source)
                    if book == "15":
                        self.assertIn((*key[:-1], "reopen"), source)
                    inputs.add((book, sheet))
            self.assertEqual(inputs, set(sheets))

    def test_inheritance_and_discard_counts(self):
        totals = {}
        for row in rows("counts.csv"):
            sample = row.pop("sample")
            row.pop("part")
            counts = {k: int(v) for k, v in row.items()}
            self.assertLessEqual(counts["inherited"], counts["lossless"])
            self.assertEqual(counts["horizontal"] + counts["vertical"],
                             counts["lossless"] + counts["discarded"])
            self.assertGreater(counts["xml_saved"], 0)
            inherited, discarded = totals.get(sample, (0, 0))
            totals[sample] = (inherited + counts["inherited"], discarded + counts["discarded"])
        self.assertEqual(totals, {
            "workbook8": (0, 48_111_001), "workbook14": (0, 48_111_001),
            "workbook15": (0, 17_806_495),
        })

    def test_physical_edges_keep_effective_formats(self):
        for workbook, points in (("full.csv", 26), ("native.csv", 26), ("mixed.csv", 32)):
            observations = {}
            for row in rows(workbook):
                variant = row.pop("variant")
                key = tuple(row.pop(k) for k in ("sheet", "address", "phase"))
                # Excel may shrink UsedRange even when the terminal XF survives.
                row.pop("used")
                self.assertNotIn(key, observations.setdefault(variant, {}))
                observations[variant][key] = row
            for phase in ("open", "reopen"):
                self.assertEqual(sum(k[-1] == phase for k in observations["edge"]), points)
            self.assertEqual(observations["edge"], observations["optimized-edge"])
