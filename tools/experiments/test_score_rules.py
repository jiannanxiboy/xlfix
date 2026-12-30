"""Check the paired scoring model and published sample scores."""
from collections import defaultdict
from contextlib import redirect_stdout
import csv
from io import StringIO
import re
from statistics import median
import unittest

import score_rules as scores


class RuleScoresTest(unittest.TestCase):
    def test_reference_scales(self):
        times = defaultdict(list)
        sizes = {}
        with scores.ARCHIVE.open(encoding="utf-8-sig", newline="") as stream:
            for row in csv.DictReader(stream):
                if row["group"] == "default":
                    times[row["sample"]].append(int(row["open_ms"]))
                    sizes[row["sample"]] = int(row["bytes"])
        self.assertEqual(len(times), 11)
        self.assertEqual(median(map(median, times.values())), scores.TIME_MS)
        self.assertEqual(median(sizes.values()), scores.SIZE_BYTES)

    def test_absolute_and_relative_savings(self):
        # Both normalized savings are 1/2.
        self.assertEqual(scores.score(200, 100, 100), 50)
        self.assertLess(scores.score(20, 10, 100), 50)    # same percentage, fewer units
        self.assertLess(scores.score(400, 300, 100), 50)  # same units, lower percentage
        self.assertGreater(scores.score(200, 199, 100), 0)
        self.assertEqual(scores.score(200, 200, 100), 0)
        self.assertEqual(scores.score(100, 200, 100), -50)
        self.assertLess(scores.score(10**9, 1, 100), 100)

    def test_combine_within_file_before_median(self):
        t, z = scores.TIME_MS, scores.SIZE_BYTES
        pairs = {"example": {
            1: [(2*t, t), (z, z)],
            2: [(t, t), (2*z, z)],
            3: [(t, t), (z, z)],
        }}
        default = scores.ranking(pairs)[0]
        self.assertAlmostEqual(default.by_sample[1], 35)
        self.assertAlmostEqual(default.by_sample[2], 15)
        self.assertAlmostEqual(default.total, 15)
        self.assertEqual(scores.ranking(pairs, 0.5)[0].total, 25)
        self.assertEqual(scores.ranking(pairs, 0.8)[0].by_sample[1], 40)
        self.assertEqual(scores.ranking(pairs, 0)[0].by_sample[1], 0)
        self.assertEqual(scores.ranking(pairs, 1)[0].by_sample[2], 0)
        for weight in (-0.1, 1.1, float("nan")):
            with self.assertRaises(ValueError):
                scores.ranking(pairs, weight)

    def test_leave_one_out(self):
        self.assertEqual(scores.leave_one_out([1]), "—")
        self.assertEqual(scores.leave_one_out([1, 4]), "1.00–4.00")
        self.assertEqual(scores.leave_one_out([3, 0, 1]), "0.50–2.00")
        self.assertEqual(scores.leave_one_out([3, 0, 1, 9]), "1.00–3.00")

    def test_archive_pairing_and_sensitivity(self):
        pairs = scores.comparisons(scores.ARCHIVE)
        self.assertEqual(sum(map(len, pairs.values())), 19)
        self.assertEqual(pairs["compact-links"][8][0], (48202, 22895))
        self.assertEqual(set(pairs["blank-styles"]), {8, 15})
        self.assertEqual(pairs["blank-styles"][15][0], (15231, 6866))
        expected = ["blank-styles", "compact-links", "normal-view", "dead-names", "unused-names"]
        for weight in (0.3, 0.5, 0.7):
            self.assertEqual([r.rule for r in scores.ranking(pairs, weight)], expected)
        self.assertEqual(scores.ranking(pairs, 0.2)[2].rule, "dead-names")
        self.assertEqual(scores.ranking(pairs, 0.9)[1].rule, "compact-links")
        for round_id, opened in zip("123", (15162, 15351, 15231)):
            single = scores.comparisons(scores.ARCHIVE, round_id)
            self.assertEqual(single["blank-styles"][15][0][0], opened)
            self.assertEqual([r.rule for r in scores.ranking(single)], expected)

    def test_documentation_follows_overview(self):
        docs = scores.ARCHIVE.parents[3]
        rules = (docs / "rules.md").read_text(encoding="utf-8")
        rows = [line for line in rules.splitlines() if line.startswith(("| `repair` |", "| `optimize` |"))]
        repairs = [row for row in rows if row.startswith("| `repair` |")]
        self.assertTrue(repairs)
        self.assertEqual(rows[:len(repairs)], repairs)
        files = defaultdict(set)
        with (docs / "repaired.csv").open(encoding="utf-8-sig", newline="") as stream:
            for sample in csv.DictReader(stream):
                for rule in sample["actions"].split():
                    files[rule].add(sample["file"])
        counts = []
        for row in repairs:
            rule = row.split("`")[3]
            counts.append(len(files[rule]))
            self.assertEqual(int(row.split("|")[-4]), counts[-1], rule)
            self.assertEqual(row.split("|")[-3].strip(), "—")
        self.assertEqual(counts, sorted(counts, reverse=True))
        order = [row.split("`")[3] for row in rows]
        details = rules.split("## 修复规则详解\n", 1)[1].split("## 相关资料\n", 1)[0]
        repair, optimize = details.split("## 优化规则详解\n")
        self.assertEqual(re.findall(r"^### ([\w-]+)$", repair, re.M), order[:len(repairs)])
        self.assertEqual(re.findall(r"^### ([\w-]+)$", optimize, re.M), order[len(repairs):])

        def check_order(names):
            self.assertEqual(names, sorted(names, key=order.index))

        goals = rules.split("## 目标与规则对照表\n", 1)[1].split("## 如何选择动作\n", 1)[0]
        self.assertEqual(re.findall(r"^\| `(\w+)`", goals, re.M), ["recovery", "startup", "style", "runtime", "size"])
        for row in goals.splitlines():
            check_order(re.findall(r"\]\(#([\w-]+)\)", row))
        samples = (docs / "archive/reports/sample-experiments.md").read_text(encoding="utf-8")
        experiments = samples.split("## 优化实验的收益与代价\n", 1)[1].split("\n## ", 1)[0]
        names = re.findall(r"\]\(\.\./\.\./rules\.md#([\w-]+)\)", experiments)
        self.assertTrue(names)
        check_order(names)

    def test_published_tables(self):
        self.assertEqual(scores.rust_scores(), scores.RUST_SCORES.read_text(encoding="utf-8"))
        pairs = scores.comparisons(scores.ARCHIVE)
        output = StringIO()
        with redirect_stdout(output):
            scores.report(pairs)
        docs = scores.ARCHIVE.parents[3]
        ranking, details, samples = output.getvalue().strip().split("\n\n")
        rules = (docs / "rules.md").read_text(encoding="utf-8")
        self.assertIn(ranking, rules)
        self.assertIn(details, rules)
        overview = [(line.split("`")[3], *map(str.strip, line.split("|")[-3:-1]))
                    for line in rules.splitlines() if line.startswith("| `optimize` |")]
        self.assertEqual(overview, [(r.rule, f"{r.total:.2f}", "默认" if r.total > 50 else "可选")
                                    for r in scores.ranking(pairs)])
        self.assertIn(samples, (docs / "archive/reports/sample-experiments.md").read_text(encoding="utf-8"))
