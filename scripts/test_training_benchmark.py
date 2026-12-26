"""Check what the streaming trainer measures before comparing performance."""
import contextlib
import io
import json
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

import benchmark_streaming_training as bench


class TrainingBenchmark(unittest.TestCase):
    def setUp(self):
        self.rows = {
            name: {"times_ns": {"oxid": [125]*30, "rust": [100]*30},
                   "rss_samples_bytes": {"oxid": [150]*30, "rust": [100]*30},
                   "epochs_to_target": 3, "oxid_over_rust": 1.25}
            for name in bench.WORKLOADS
        }

    def test_prefetch_changes_only_oxid_file_loading(self):
        args = (["oxid", "rust"], "dataset", 10, 32, "0.02")
        sequential = bench.commands(*args)
        parallel = bench.commands(*args, prefetch=True)
        self.assertEqual(sequential["rust"], parallel["rust"])
        self.assertNotIn("--prefetch", sequential["oxid"])
        self.assertEqual(parallel["oxid"], ["oxid", "dataset", "10", "32", "--prefetch", "--target-loss", "0.02"])

    def test_full_training_corpus_and_paired_samples_are_required(self):
        def budget():
            return bench.evaluate_workloads(self.rows, 30, bench.WORKLOADS, "Streaming training")
        self.assertTrue(budget()["passed"])
        self.rows["buffered-stream"]["times_ns"]["oxid"][0] = 0
        with self.assertRaises(ValueError):
            budget()
        self.rows["buffered-stream"]["times_ns"]["oxid"][0] = 125
        self.rows["short-final-batch"]["rss_samples_bytes"]["rust"].pop()
        with self.assertRaises(ValueError):
            budget()
        del self.rows["short-final-batch"]
        with self.assertRaises(ValueError):
            budget()

    def test_insufficient_rounds_rejected_before_build(self):
        with patch("sys.argv", ["benchmark", "--oxid", "unused", "--llvm-bin", "unused",
                               "--output", "unused", "--rounds", "29", "--check-budget"]), \
                contextlib.redirect_stderr(io.StringIO()), self.assertRaises(SystemExit) as error:
            bench.main()
        self.assertEqual(error.exception.code, 2)

    def test_over_budget_retains_raw_samples_and_returns_failure(self):
        self.rows["buffered-stream"]["rss_samples_bytes"]["oxid"][0] = 151
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp)
            for name in ("clang", "opt", "ld.lld", "ld64.lld"):
                (path / name).write_text("test")
            output = path / "bench.json"
            args = ["benchmark", "--output", str(output), "--check-budget", "--prefetch",
                    "--oxid", __file__, "--time-bin", __file__, "--llvm-bin", tmp, "--rustc", __file__]
            with patch("sys.argv", args), patch.object(bench, "prepare", return_value=("ox", "rs", {})), \
                    patch.object(bench, "preflight", return_value=[]) as checks, \
                    patch.object(bench, "checked", return_value="version"), \
                    patch.object(bench, "compare", return_value=self.rows) as compare, \
                    contextlib.redirect_stderr(io.StringIO()), contextlib.redirect_stdout(io.StringIO()):
                self.assertEqual(bench.main(), 1)
                self.assertTrue(checks.call_args.args[-1])
                self.assertEqual(compare.call_args.args[-2:], (True, 30))
            report = json.loads(output.read_bytes())
            self.assertEqual(report["budget"]["violations"], ["buffered-stream peak RSS"])
            self.assertEqual(len(report["geometric_mean_ratio_ci95"]), 2)
            self.assertEqual(report["workloads"]["buffered-stream"]["rss_samples_bytes"]["oxid"][0], 151)
            self.assertTrue(report["prefetch"])


if __name__ == "__main__":
    unittest.main()
