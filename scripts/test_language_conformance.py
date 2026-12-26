"""Negative controls for comparing Oxid language implementations."""
import json
from pathlib import Path
import subprocess
import tempfile
import unittest
from unittest.mock import patch

import verify_language_conformance as checks


class ConformanceTests(unittest.TestCase):
    def test_reviewed_examples_stay_present(self):
        cases = checks.load_cases()
        self.assertEqual(len({row["section"] for row in cases}), 18)
        self.assertEqual({key: sum(key in row for row in cases) for key in checks.OUTCOMES},
                         {"value": 28, "reject": 12, "runtime": 13})
        self.assertTrue(any("helper" in row and "value" in row for row in cases))
        self.assertTrue(any("helper" in row and "reject" in row for row in cases))

    def test_malformed_and_incomplete_cases_are_not_executed(self):
        original = checks.load_cases()
        error = next(row for row in original if "runtime" in row)
        with tempfile.TemporaryDirectory() as folder:
            path = Path(folder) / "input.json"
            rest = [r for r in original if r is not error]
            for invalid in ([], original + original[:1], [r for r in original if "reject" not in r],
                            [{**error, "at": "missing"}, *rest],
                            [{**error, "value": "7"}, *rest],
                            [{**error, "section": "future"}, *rest], [{**error, "runtime": "E0300"}, *rest]):
                path.write_text(json.dumps({"edition": "typed-preview", "cases": invalid}))
                with self.assertRaises(ValueError):
                    checks.load_cases(path)

    def test_wrong_status_value_error_or_position_fails(self):
        case = next(row for row in checks.load_cases() if row["name"] == "checked-add")
        line, column = checks.position(case)
        marker = f"main.ox:{line}:{column}"
        message = f"error[E0604] (oir-run): overflow\n  --> {marker}\n"
        for status, stdout, stderr, expected in (
                (0, "41\n", "", {"value": "42"}),
                (0, "42\n", "warning", {"value": "42"}),
                (1, "42\n", message, case),
                (0, "", message, case),
                (1, "", message.replace("E0604", "E0607"), case),
                (1, "", message.replace(marker, "main.ox:1:1"), case),
                (1, "", message + message, case)):
            completed = subprocess.CompletedProcess(["oxid"], status, stdout.encode(), stderr.encode())
            with patch.object(checks.subprocess, "run", return_value=completed), self.assertRaises(ValueError):
                checks.check_execution(["oxid"], ".", {}, expected, {})

    def test_successful_summary_cannot_hide_rejection(self):
        case = next(row for row in checks.load_cases() if "reject" in row)
        summary = {"kind": "check-summary", "edition": "typed-preview", "success": True, "errors": 0}
        completed = subprocess.CompletedProcess(["oxid"], 1, json.dumps(summary).encode(), b"")
        with patch.object(checks.subprocess, "run", return_value=completed), self.assertRaises(ValueError):
            checks.check_project("oxid", ".", {}, case, {})

    def test_conformance_is_exercised_by_every_native_job(self):
        workflow = (checks.ROOT / ".github/workflows/ci.yml").read_text(encoding="utf-8")
        self.assertEqual(workflow.count("scripts/verify_language_conformance.py "), 4)
        for host in ("current-macos-native", "current-windows-native", "current-native", "linux-arm64-native"):
            self.assertIn("/" + host + '/conformance"', workflow)


if __name__ == "__main__":
    unittest.main()
