"""The public CI exercises freshness, rollback and regression limits without Excel files."""
from contextlib import redirect_stderr
import csv
import json
from copy import deepcopy
from io import StringIO
from pathlib import Path
from tempfile import TemporaryDirectory
from types import SimpleNamespace
import unittest
from unittest.mock import patch

from benchmark import attach_open_times, reuse_open_times
from check_baseline import CURRENT_GOALS
import bench_compression as paired
import check_docs
import refresh
import update_docs as docs


def sample(ms=500):
    return {
        "input_sha256": "a" * 64, "output_sha256": "b" * 64, "content_sha256": "c" * 64,
        "actions_sha256": "d" * 64, "input_bytes": 2000, "output_bytes": 1000,
        "wall_ms": [ms] * 3, "engine_ms": [ms] * 3, "diagnosed_ms": [1] * 3,
        "cpu_ms": [1] * 3, "rules": {"test": 1}, "fallback": 0,
        "sheets": 3, "input_open_ms": 2345, "input_open_error": None, "output_open_ms": 678,
    }


def snapshot():
    return {"schema": 1, "samples": {"workbook1.xlsx": sample(), "workbook2.xlsx": sample()},
            "rounds": 3, "source_sha256": "f" * 64, "previous": None,
            "measured_at": "2026-01-01", "environment": {}, "excel": {"version": "16.0.1"}}


class ExcelReuseTests(unittest.TestCase):
    def test_reuse_is_explicit_dated_and_bound_to_exact_files_and_actions(self):
        previous, fresh = snapshot(), snapshot()
        previous["excel"]["measured_at"] = "2025-12-24"
        fresh["samples"]["workbook1.xlsx"]["sheets"] = 0
        reuse_open_times(fresh, previous)
        self.assertEqual(fresh["samples"], previous["samples"])
        self.assertTrue(fresh["excel"]["reused"])
        self.assertNotIn("reused", previous["excel"])
        self.assertIn("2025-12-24", docs.render(fresh)[docs.ROOT / "docs/samples.md"])
        for key in ("input_sha256", "output_sha256", "actions_sha256"):
            other = snapshot()
            other["samples"]["workbook2.xlsx"][key] = "0" * 64
            with self.assertRaises(ValueError):
                reuse_open_times(other, previous)
        del fresh["samples"]["workbook1.xlsx"]
        with self.assertRaises(ValueError):
            reuse_open_times(fresh, previous)


class PairedTests(unittest.TestCase):
    def test_repair_pairs_require_equal_bytes_policy_and_actions(self):
        with TemporaryDirectory() as directory:
            root = Path(directory)
            src = root / "workbook1.xls"
            src.write_bytes(b"original")
            args = SimpleNamespace(before="old", exe="new", rounds=2, keep=None)
            for change in ("none", "bytes", "policy", "actions"):
                order = []

                def run(exe, source, dest, current, policies, scope):
                    self.assertEqual((source, scope), (src, "repair"))
                    order.append(exe)
                    policies[exe] = "different" if current and change == "policy" else scope
                    dest.write_bytes(b"different" if current and change == "bytes" else b"fixed")
                    return [], [2 if current and change == "actions" else 1], []

                def compare():
                    with patch.object(paired.subprocess, "run"), patch.object(paired, "measure", run):
                        paired.bench(args, root, stream=StringIO(), hashes={src: paired.digest(src)},
                                     scope="repair", require_identical=True)

                if change == "none":
                    compare()
                    self.assertEqual(order, ["old", "new", "new", "old"])
                else:
                    with self.assertRaisesRegex(ValueError, "different policy"):
                        compare()
                    (root / "out.xls").unlink()


class PublishedGoalTests(unittest.TestCase):
    def test_benchmark_goal_names_and_archive_links(self):
        for path in [docs.LATEST, *docs.ARCHIVE.glob("*.json")]:
            with self.subTest(snapshot=path.name):
                record = json.loads(path.read_text(encoding="utf-8"))
                self.assertEqual(record["policy"]["goals"], list(CURRENT_GOALS))
                if path != docs.LATEST:
                    self.assertEqual(docs.identity(record), path.stem)
                docs.baseline(record)


class RegressionTests(unittest.TestCase):
    def test_sum_before_median(self):
        data = snapshot()
        a, b = data["samples"].values()
        a["wall_ms"], b["wall_ms"] = [1, 1, 99], [99, 1, 1]
        self.assertEqual(docs.batch(data, "wall_ms"), 100)

    def test_strict_thresholds(self):
        old = snapshot()
        new = deepcopy(old)
        a = new["samples"]["workbook1.xlsx"]
        a.update(wall_ms=[600] * 3, output_bytes=1010)
        self.assertEqual(docs.compare(old, new), ([], []))
        a.update(wall_ms=[600.01] * 3, output_bytes=1011)
        warnings, review = docs.compare(old, new)
        self.assertEqual(len(warnings), 3)  # batch time, sample time and sample size
        self.assertFalse(review)
        a.update(engine_ms=[601] * 3, output_bytes=1021)
        self.assertEqual(len(docs.compare(old, new)[0]), 6)

    def test_both_file_limits_are_required(self):
        for before, after in ((100, 200), (1000, 1200), (1000, 1101)):
            old = snapshot()
            old["samples"]["workbook1.xlsx"] = sample(before)
            new = deepcopy(old)
            new["samples"]["workbook1.xlsx"] = sample(after)
            self.assertFalse(any("workbook1" in w for w in docs.compare(old, new)[0]))

    def test_changed_inputs_and_actions(self):
        old = snapshot()
        new = deepcopy(old)
        a, b = new["samples"].values()
        a.update(input_sha256="9" * 64, wall_ms=[99999] * 3)
        b.update(output_sha256="7" * 64, rules={"other": 2})
        warnings, review = docs.compare(old, new)
        self.assertFalse(warnings)
        self.assertEqual(len(review), 3)
        self.assertIn("解压内容一致", review[-1])
        b["content_sha256"] = "0" * 64
        self.assertIn("变化", docs.compare(old, new)[1][-1])

    def test_real_historical_scale_of_regression(self):
        old = snapshot()
        old["samples"]["workbook13.xlsx"] = sample(104)
        new = deepcopy(old)
        new["samples"]["workbook13.xlsx"] = sample(2613)
        warnings, _ = docs.compare(old, new)
        self.assertTrue(any("workbook13.xlsx 引擎" in w for w in warnings))


class DocsTests(unittest.TestCase):
    def setUp(self):
        tmp = TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        # Match refresh.ROOT even when Windows supplies an 8.3 alias for TEMP.
        self.root = Path(tmp.name).resolve()
        self.latest = self.root / "docs/latest.json"
        self.enterContext(patch.multiple(docs, ROOT=self.root, LATEST=self.latest,
                                         ARCHIVE=self.root / "archive"))
        self.enterContext(patch.multiple(check_docs, LATEST=self.latest, SAMPLE=self.root / "sample"))
        self.enterContext(patch.object(check_docs, "manifest", return_value={
            "workbook1.xlsx": "a" * 64, "workbook2.xlsx": "a" * 64}))
        self.enterContext(patch.object(check_docs, "fingerprint", return_value="f" * 64))
        self.files = [self.root / "README.md", self.root / "docs/samples.md"]
        self.latest.parent.mkdir()
        for p in self.files:
            p.write_text(f"prefix\n{docs.START}\n{docs.END}\nsuffix", encoding="utf-8")
        self.data = snapshot()
        docs.publish(self.data, None)

    def test_document_drift_and_missing_markers(self):
        check_docs.check(strict=True)
        for p in self.files:
            text = p.read_text(encoding="utf-8")
            self.assertTrue(text.startswith("prefix") and text.endswith("suffix"))
            p.write_text(text.replace("1.000", "2.000"), encoding="utf-8")
            with self.assertRaises(ValueError):
                check_docs.check()
            p.write_text(text, encoding="utf-8")
        for invalid in ("", docs.END + docs.START, docs.START * 2 + docs.END):
            with self.assertRaises(ValueError):
                docs.replace_block(invalid, "body")

    def test_sample_table_only_uses_current_run(self):
        data = deepcopy(self.data)
        data["previous"] = docs.identity(self.data)
        data["samples"]["workbook1.xlsx"]["engine_ms"] = [322, 318, 329]
        data["samples"]["workbook2.xlsx"].update(input_open_ms=None, input_open_error=-2146827284)
        # Rendering the current results needs no access to historical data.
        table = docs.render(data)[self.files[1]]
        self.assertEqual(table.count("\n|---"), 1)
        self.assertEqual(sum(line.startswith("|") for line in table.splitlines()), 4)
        self.assertIn("| 样本 | 工作表数 | 原件体积 | 副本体积 | 缩减比例 | 原件打开 ms | 副本打开 ms | 引擎执行 ms |", table)
        self.assertIn("| 1 | 3 | 1.95 KiB | 1000 B | 50.00% | 2,345 | 678 | 322 |", table)
        self.assertIn("| 失败 | 678 | 500 |", table)
        for word in ("上次", "预警", "复核", "归档", "源码指纹", "archive/"):
            self.assertNotIn(word, table)

    def test_excel_pairing_and_rejected_timings(self):
        log = self.root / "open.csv"
        rows = [
            ["workbook1.xlsx", "input", "16.0.1", "", "", "-2146827284", "a" * 64],
            ["workbook1.xlsx", "output", "16.0.1", "3", "370", "", "b" * 64],
            ["workbook2.xlsx", "input", "16.0.1", "4", "910", "", "a" * 64],
            ["workbook2.xlsx", "output", "16.0.1", "4", "380", "", "b" * 64],
        ]

        def read(values):
            with log.open("w", newline="", encoding="utf-8") as f:
                writer = csv.writer(f)
                writer.writerow("file kind excel sheets open_ms error sha256".split())
                writer.writerows(values)
            data = deepcopy(self.data)
            attach_open_times(data, log)
            return data["samples"].values()

        first, second = read(rows[::-1])
        self.assertIsNone(first["input_open_ms"])
        self.assertEqual((first["sheets"], first["output_open_ms"]), (3, 370))
        self.assertEqual(second["input_open_ms"], 910)
        for bad in (rows[:-1], rows + rows[:1]):
            with self.assertRaises(ValueError):
                read(bad)
        for i, j, value in ((1, 6, "9" * 64), (0, 5, ""), (0, 5, "-1"), (3, 4, ""), (2, 3, "5"),
                            (2, 3, ""), (1, 2, "16.0.2"), (3, 5, "-1"), (3, 4, "0")):
            bad = deepcopy(rows)
            bad[i][j] = value
            with self.assertRaises(ValueError):
                read(bad)

    def test_local_warning_release_failure_and_private_inputs(self):
        with patch.object(check_docs, "fingerprint", return_value="h" * 64):
            log = StringIO()
            with redirect_stderr(log):
                check_docs.check()
            self.assertIn("Stale", log.getvalue())
            with self.assertRaisesRegex(ValueError, "Stale"):
                check_docs.check(strict=True)
        with patch.object(check_docs, "inputs", return_value={}):
            with self.assertRaisesRegex(ValueError, "workbook1"):
                check_docs.check(samples=True)

    def test_staged_publication_must_match_measured_outputs(self):
        staged = self.root / "index.csv"
        rows = ["file,sample_sha256,output_sha256"] + [
            f"{name},{x['input_sha256']},{x['output_sha256']}" for name, x in self.data["samples"].items()]
        staged.write_text("\n".join(rows), encoding="utf-8")
        check_docs.check(strict=True, staged=staged)
        for invalid in (rows + rows[-1:], rows[:-1], [s.replace("b" * 64, "c" * 64) for s in rows]):
            staged.write_text("\n".join(invalid), encoding="utf-8")
            with self.assertRaisesRegex(ValueError, "Staged"):
                check_docs.check(strict=True, staged=staged)

    def test_published_batch_requires_current_manifest_and_intact_files(self):
        folder = self.root / "repaired"
        folder.mkdir()
        index = self.root / "index.csv"
        book = folder / "workbook1.xlsx"
        book.write_bytes(b"fixed")
        sha = refresh.digest(book)
        item = dict(sample(), output_sha256=sha, output_bytes=5)
        data = {"samples": {book.name: item}}
        header = "file,sample_sha256,output_sha256,scope,compression,sample_bytes,output_bytes,actions\n"
        row = f"{book.name},{item['input_sha256']},{sha},optimize,excel,2000,5,test\n"
        with patch.multiple(refresh, INDEX=index, OUT=folder), patch.object(check_docs, "check", return_value=data):
            index.write_text(header + row, encoding="utf-8")
            refresh.check_published()
            for bad in ("", row + row, row.replace("excel", "fast"), row.replace(sha, "0" * 64)):
                index.write_text(header + bad, encoding="utf-8")
                with self.assertRaisesRegex(RuntimeError, "Published"):
                    refresh.check_published()
            index.write_text(header + row, encoding="utf-8")
            book.write_bytes(b"other")
            with self.assertRaisesRegex(RuntimeError, "modified"):
                refresh.check_published()
            book.unlink()
            with self.assertRaisesRegex(RuntimeError, "Missing"):
                refresh.check_published()

    def test_archive_and_rollback(self):
        data = deepcopy(self.data)
        data["previous"] = docs.identity(self.data)
        data["samples"]["workbook1.xlsx"]["wall_ms"] = [700] * 3
        original = [p.read_bytes() for p in self.files + [self.latest]]
        write = docs.atomic_write

        def interrupt(path, body):
            if path == self.latest:
                raise OSError("disk full")
            write(path, body)

        with patch.object(docs, "atomic_write", side_effect=interrupt):
            with self.assertRaises(OSError):
                docs.publish(data, self.data)
        self.assertEqual(original, [p.read_bytes() for p in self.files + [self.latest]])
        docs.publish(data, self.data)
        self.assertEqual(docs.baseline(data), self.data)
        log = StringIO()
        with redirect_stderr(log), patch.dict("os.environ", GITHUB_ACTIONS="true"):
            check_docs.check(strict=True)
        self.assertIn("::warning file=docs/samples.md::workbook1.xlsx CLI", log.getvalue())
        next(docs.ARCHIVE.glob("*.json")).write_text("{}", encoding="utf-8")
        with self.assertRaisesRegex(ValueError, "checksum"):
            check_docs.check(strict=True)

    def test_workspace_manifest_and_modules(self):
        for crate in ("xlfix-cli", "xlfix-core", "xlfix-native", "xlfix-wasm"):
            package = self.root / "crates" / crate
            (package / "src").mkdir(parents=True)
            for file in ("Cargo.toml", "src/lib.rs", "build.rs"):
                before = docs.fingerprint(self.root)
                (package / file).write_bytes(b"source")
                self.assertNotEqual(before, docs.fingerprint(self.root))

    def test_checkout_eol_and_source_changes(self):
        (self.root / "src").mkdir()
        p = self.root / "src/policy.rs"
        p.write_bytes(b"same\n")
        digest = docs.fingerprint(self.root)
        p.write_bytes(b"same\r\n")
        (self.root / "README.md").write_bytes(b"edit")
        self.assertEqual(docs.fingerprint(self.root), digest)
        p.write_bytes(b"other\n")
        self.assertNotEqual(docs.fingerprint(self.root), digest)
        p.write_bytes(b"same\n")
        (self.root / "Cargo.lock").write_bytes(b"version")
        self.assertNotEqual(docs.fingerprint(self.root), digest)
