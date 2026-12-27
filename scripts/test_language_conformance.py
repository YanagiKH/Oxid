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
        self.assertEqual(len({row["section"] for row in cases}), 39)
        self.assertEqual({key: sum(key in row for row in cases) for key in checks.OUTCOMES},
                         {"value": 118, "reject": 63, "runtime": 24, "process": 11})
        prefix = "return-borrow-argument-"
        self.assertEqual({row["name"][len(prefix):] for row in cases
                          if row["section"] == "Reference results" and row["name"].startswith(prefix)},
                         {"shared", "exclusive", "forwarded", "identity", "overlap", "moved",
                          "mismatch", "hidden", "public", "generic"})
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

    def test_unicode_primary_location_uses_scalar_columns_and_utf8_offsets(self):
        case = next(row for row in checks.load_cases() if row["name"] == "module-bad-return")
        self.assertEqual(checks.position(case), (2, 20))
        start = case["helper"].encode().index(b"true")
        primary = dict(path="src/helper.ox", start=start, end=start+4, line=2, column=20)
        diagnostic = dict(kind="diagnostic", severity="error", code="E0300", primary=primary)
        summary = dict(kind="check-summary", edition="typed-preview", success=False, errors=1)
        for fields in ({}, {"path": "src/main.ox"}, {"start": start-3}, {"column": 23}):
            row = {**diagnostic, "primary": {**primary, **fields}}
            output = json.dumps(row) + "\n" + json.dumps(summary) + "\n"
            result = subprocess.CompletedProcess(["oxid"], 1, output.encode(), b"")
            with patch.object(checks.subprocess, "run", return_value=result):
                if fields:
                    with self.assertRaises(ValueError):
                        checks.check_project("oxid", ".", {}, case, {})
                else:
                    self.assertEqual(checks.check_project("oxid", ".", {}, case, {}), (2, 20))

    def test_secondary_location_and_suffix_matches_cannot_replace_the_primary_file(self):
        case = next(row for row in checks.load_cases() if row["name"] == "module-divide-zero")
        prefix = "error[E0607] (oir-run): division by zero\n"
        for path in ("src/helper.ox", r"C:\Oxid\src\helper.ox"):
            self.assertEqual(checks.diagnostic_location(prefix + f"  --> {path}:2:23\n",
                                                        "E0607", case), (2, 23))
        for locations in (
                "  --> src/main.ox:2:23\n  ::: src/helper.ox:2:23\n",
                "  --> src/not-helper.ox:2:23\n",
                "  --> src/helper.ox:2:23\n  --> src/main.ox:2:23\n",
                "  ::: src/helper.ox:2:23\n"):
            with self.assertRaises(ValueError):
                checks.diagnostic_location(prefix + locations, "E0607", case)

    def test_diagnostic_file_must_be_a_declared_example_source(self):
        original = checks.load_cases()
        value = next(row for row in original if "value" in row)
        error = next(row for row in original if "runtime" in row and "helper" not in row)
        with tempfile.TemporaryDirectory() as folder:
            path = Path(folder) / "input.json"
            for row, filename in ((value, "main.ox"), (error, "helper.ox"),
                                  (error, "../main.ox"), (error, "other.ox")):
                invalid = [{**r, "at_file": filename} if r is row else r for r in original]
                path.write_text(json.dumps({"edition": "typed-preview", "cases": invalid}))
                with self.assertRaises(ValueError):
                    checks.load_cases(path)

    def test_binary_process_results_keep_exact_bytes_arguments_and_status(self):
        contract = dict(args=["--", "🦀", ""], stdin_hex="80ff", stdout_hex="00ff0d0a", exit=17)
        for status, out, err in ((17, b"\x00\xff\r\n", b""), (0, b"\x00\xff\r\n", b""),
                                 (17, b"\x00\xff\n", b""), (17, b"\x00\xff\r\n", b"unexpected")):
            result = subprocess.CompletedProcess([], status, out, err)
            with patch.object(checks.subprocess, "run", return_value=result) as launch:
                report = {}
                if status == 17 and out == bytes.fromhex(contract["stdout_hex"]) and not err:
                    checks.check_process(["trial"], ".", {}, contract, report)
                    self.assertEqual(report["command"], ["trial", "--", "🦀", ""])
                    self.assertEqual(launch.call_args.kwargs["input"], b"\x80\xff")
                else:
                    with self.assertRaises(ValueError):
                        checks.check_process(["trial"], ".", {}, contract, report)

    def test_process_contract_rejects_malformed_inputs_and_status(self):
        valid = dict(args=[], stdin_hex="", stdout_hex="", exit=0)
        for fields in (dict(args="abc"), dict(args=[False]), dict(args=["a\0b"]),
                       dict(args=["x"]*17), dict(args=["🦀"*65]), dict(exit=True), dict(exit=256),
                       dict(exit=-1), dict(stdin_hex="0"), dict(stdin_hex="00 ff"),
                       dict(stdout_hex="xx"), dict(stdout_hex="00"*4097), dict(unexpected=0)):
            with self.subTest(fields=fields), self.assertRaises(ValueError):
                checks.validate_process("input", {**valid, **fields})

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
