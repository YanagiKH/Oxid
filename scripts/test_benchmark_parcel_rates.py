"""Checks on the parcel workload, independent of the native toolchain."""
import contextlib
import io
from pathlib import Path
import subprocess
import tempfile
import unittest
from unittest.mock import patch

import benchmark_parcel_rates as bench


class ParcelBenchmark(unittest.TestCase):
    def test_domain_precedence_and_rounding_at_each_price_boundary(self):
        self.assertEqual([bench.price(*case) for case in bench.LIMITS],
                         [-1, -1, -1, -1, -2, -2, -3, -3, 350, 525, 623, 885, 13073])
        for zone, base, step in [(1, 350, 65), (2, 550, 100), (3, 750, 135)]:
            for block in range(60):
                expected = base + block * step
                for grams in (block * 500 + 1, block * 500 + 500):
                    self.assertEqual(bench.price(grams, zone, 0), expected)
                    self.assertEqual(bench.price(grams, zone, 1), (3 * expected + 1) // 2)

    def test_only_the_three_fixed_workloads_are_measured(self):
        self.assertEqual(bench.WORKLOADS, {"text": "text", "batch": "batch", "mixed": "batch"})
        with self.assertRaises(ValueError):
            next(bench.rows("small"))
        expected = {
            "text": (180013, 1, "7619808cc19d61435ea4eba4ee08965ff1dc5e76cfed6daea2bd9f75a76c5917"),
            "batch": (180013, 32, "5a1a833232d5b372cabb531efeb8fc4f4333def6860d2a0229ceda71b87b8cdd"),
            "mixed": (360013, 32, "79b75d068b42ba2ce920f8a150ae1d5ddfc298627c2b12fdfc9b40af9d31e314"),
        }
        with tempfile.TemporaryDirectory() as root:
            for name, values in expected.items():
                path = Path(root) / name
                row = bench.fixture(name, path)
                self.assertEqual((row["rows"], row["passes"], row["output_sha256"]), values)
                self.assertEqual(row["input_sha256"], bench.digest(path))
                if name != "text":
                    self.assertEqual(row["input_bytes"], values[0] * 12)

    def test_no_timing_if_the_last_implementation_returns_wrong_prices(self):
        programs = {driver: {"oxid": ["ox"], "rust": ["rs"]} for driver in bench.DRIVERS}
        with tempfile.TemporaryDirectory() as root, \
                patch.object(bench, "fixture", return_value={"output_sha256": "ok"}), \
                patch.object(bench, "measure") as measure, \
                patch.object(bench, "measure_rss") as rss, \
                patch.object(bench, "digest", side_effect=["ok"] * 5 + ["bad"]):
            with self.assertRaisesRegex(RuntimeError, "rust price mismatch for mixed"):
                bench.compare(Path(root), programs, 30, Path("time"), 30)
            self.assertEqual(measure.call_count, 6)
            rss.assert_not_called()

    def test_invalid_text_must_match_status_output_and_diagnostic(self):
        for status, out, err in [(0, b"", b""), (2, b"350\\n", b"Invalid input on line 2\\n"),
                                 (2, b"", b"Invalid input on line 1\\n")]:
            replies = [subprocess.CompletedProcess([], 0, b"", b""),
                       subprocess.CompletedProcess([], 0, b"623\\n885\\n", b""),
                       subprocess.CompletedProcess([], status, out, err)]
            with patch.object(bench.subprocess, "run", side_effect=replies), \
                    self.assertRaisesRegex(RuntimeError, "incorrect oxid response"):
                bench.check_errors(Path("."), {"text": {"oxid": ["test"]}})

    def test_short_runs_cannot_claim_a_budget_result_or_overwrite_evidence(self):
        with tempfile.TemporaryDirectory() as temp, patch.object(bench.platform, "system", return_value="Linux"):
            dest = Path(temp) / "report.json"
            for flags in (["--runs", "0"], ["--check-budget", "--runs", "29"], []):
                if not flags:
                    dest.write_bytes(b"existing")
                args = ["bench", "oxid", "--llvm-bin", ".", "--output", str(dest), *flags]
                with patch("sys.argv", args), contextlib.redirect_stderr(io.StringIO()), \
                        self.assertRaises(SystemExit) as caught:
                    bench.main()
                self.assertEqual(caught.exception.code, 2)
            self.assertEqual(dest.read_bytes(), b"existing")


if __name__ == "__main__":
    unittest.main()
