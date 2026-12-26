"""Check independent UTF-8 oracle coverage and lock-refusal controls."""
import copy
import json
from pathlib import Path
import platform
import shutil
import tempfile
import tomllib
from types import SimpleNamespace
import unittest
from unittest.mock import patch

import benchmark_utf8_application as benchmark
import verify_utf8_text_app as app
from benchmark_utf8_application import record_confidence_intervals, rss_bytes


class Utf8Budget(unittest.TestCase):
    def setUp(self):
        self.rows = {
            name: {"times_ns": {"oxid": [125] * 30, "rust": [100] * 30},
                   "rss_samples_bytes": {"oxid": [150] * 30, "rust": [100] * 30}}
            for name in ("ascii-log", "mixed-newlines", "multilingual")
        }

    def test_inclusive_limits_and_exact_even_median(self):
        self.assertTrue(benchmark.evaluate_budget(self.rows, 30)["passed"])
        row = self.rows["ascii-log"]
        row["times_ns"]["oxid"] = [125, 126] * 15
        result = benchmark.evaluate_budget(self.rows, 30)
        self.assertEqual(result["violations"], ["geometric mean time"])
        self.assertFalse(result["passed"])

    def test_workload_outlier_and_peak_cannot_be_hidden_by_fast_inputs(self):
        for row in self.rows.values():
            row["times_ns"]["oxid"] = [25] * 30
        row = self.rows["mixed-newlines"]
        row["times_ns"]["oxid"] = [200] * 30
        self.assertTrue(benchmark.evaluate_budget(self.rows, 30)["passed"])
        row["times_ns"]["oxid"] = [201] * 30
        row["rss_samples_bytes"]["oxid"][0] = 151
        result = benchmark.evaluate_budget(self.rows, 30)
        self.assertEqual(result["violations"], ["mixed-newlines median time", "mixed-newlines peak RSS"])

    def test_incomplete_corpus_and_bad_samples_cannot_pass(self):
        with self.assertRaises(ValueError):
            benchmark.evaluate_budget(self.rows, 29)
        for metric in ("times_ns", "rss_samples_bytes"):
            for language in ("oxid", "rust"):
                for bad in ([10] * 29, [10] * 31, [0] * 30, [False] * 30, [1.0] * 30):
                    copy_rows = copy.deepcopy(self.rows)
                    copy_rows["ascii-log"][metric][language] = bad
                    with self.assertRaises(ValueError):
                        benchmark.evaluate_budget(copy_rows, 30)
        del self.rows["multilingual"]
        with self.assertRaises(ValueError):
            benchmark.evaluate_budget(self.rows, 30)

    def test_exceeded_budget_writes_all_samples_before_returning_failure(self):
        self.rows["multilingual"]["times_ns"]["oxid"] = [201] * 30
        for row in self.rows.values():
            row["oxid_over_rust"] = row["times_ns"]["oxid"][0] / 100
        with tempfile.TemporaryDirectory() as directory:
            output = Path(directory) / "result.json"
            args = ["benchmark_utf8_application.py", "--check-budget", "--output", str(output),
                    "--oxid", __file__, "--llvm-bin", directory, "--time-bin", __file__]
            with patch("sys.argv", args), patch.object(benchmark, "prepare", return_value=({}, {})), \
                    patch.object(benchmark, "verify_semantics", return_value={"controls": True}), \
                    patch.object(benchmark, "compare", return_value=self.rows) as compare, \
                    patch("sys.stderr"), patch("sys.stdout"):
                self.assertEqual(benchmark.main(), 1)
                self.assertEqual(compare.call_args.args[-1], 30)
            report = json.loads(output.read_bytes())
            self.assertFalse(report["budget"]["passed"])
            self.assertEqual(report["workloads"]["multilingual"]["times_ns"]["oxid"], [201] * 30)
            self.assertEqual(len(report["geometric_mean_ratio_ci95"]), 2)


class Utf8Oracle(unittest.TestCase):
    def test_peak_rss_reports_use_host_units(self):
        self.assertEqual(rss_bytes(b"1536\n", "Linux"), 1572864)
        self.assertEqual(rss_bytes(
            b" 0.04 real 0.02 user 0.01 sys\n 1638400 maximum resident set size\n"
            b" 667648 peak memory footprint\n", "Darwin"), 1638400)
        for invalid in (b"", b"0\n", b"1536\n2048\n", b"unexpected stderr\n1536\n"):
            with self.assertRaisesRegex(ValueError, "could not read peak RSS"):
                rss_bytes(invalid, "Linux")

    def test_utf8_benchmark_confidence_resamples_matching_rounds(self):
        reference = [7, 23, 41, 13, 19] * 6
        report = {"workloads": {
            "twice": {"times_ns": {"oxid": [2 * value for value in reference], "rust": reference}},
            "half": {"times_ns": {"oxid": reference, "rust": [2 * value for value in reference]}},
        }}
        record_confidence_intervals(report)
        self.assertEqual(report["workloads"]["twice"]["oxid_over_rust_ci95"], [2.0, 2.0])
        self.assertEqual(report["workloads"]["half"]["oxid_over_rust_ci95"], [0.5, 0.5])
        self.assertEqual(report["geometric_mean_ratio_ci95"], [1.0, 1.0])

    def test_native_build_requires_host_specific_cache_outcomes(self):
        schema = {"schema_version": 1, "edition": "typed-preview"}

        def build_result(outcome):
            rows = [{**schema, "kind": "workspace-member", "member": "app", "status": "ok"},
                    {**schema, "kind": "compile-summary", "success": True}]
            if outcome is not None:
                rows.append({**schema, "kind": "build-cache", "stage": "native-object",
                             "status": outcome})
            rows.append({**schema, "kind": "workspace-summary", "operation": "build",
                         "success": True, "total": 1, "failed": 0})
            return SimpleNamespace(stdout="\n".join(map(json.dumps, rows)).encode(), stderr=b""), 0

        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            binary = root / "app/.oxid/bin/utf8-normalize"
            binary.parent.mkdir(parents=True)
            binary.write_bytes(b"\x7fELF\x02\x01\x01" + bytes(9) + b"\x03\x00\x3e\x00")
            oracle = app.TextOracle(root, {}, {"builds": []})
            for host, wanted, accepted in (("linux", None, None), ("linux", "miss", "miss"),
                                            ("linux", "hit", "hit"), ("darwin", None, None),
                                            ("darwin", "miss", "unavailable"),
                                            ("darwin", "hit", "unavailable")):
                label = f"{host}-{wanted}"
                with self.subTest(host=host, incremental=wanted), patch.object(app.sys, "platform", host), \
                        patch.object(app.platform, "machine", return_value="x86_64"), \
                        patch.object(app.native_target, "elf_identity", return_value=b"\x03\x00\x3e\x00"), \
                        patch.object(app, "macho"), patch.object(oracle, "command") as command:
                    command.return_value = build_result(accepted)
                    oracle.build("mock", root, "dev", label, wanted)
                    self.assertEqual(oracle.report["builds"][-1]["cache"], accepted)
                    self.assertEqual("--incremental" in command.call_args.args[1], wanted is not None)
                    command.return_value = build_result("miss" if accepted != "miss" else "unavailable")
                    with self.assertRaisesRegex(ValueError, "cache outcome differs"):
                        oracle.build("mock", root, "dev", label + "-wrong", wanted)

    @unittest.skipUnless(platform.system() == "Linux", "command capture uses /dev/full")
    def test_memory_boundary_input_allowance_does_not_expand_other_capture_limits(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            default_root, text_root = root / "default", root / "text"
            default_root.mkdir()
            text_root.mkdir()
            default = app.Oracle(default_root, {}, {})
            text = app.TextOracle(text_root, {}, {})

            def invoke(stdout=b"", stderr=b""):
                def run(*args, **kwargs):
                    kwargs["stdout"].write(stdout)
                    kwargs["stderr"].write(stderr)
                    return SimpleNamespace(returncode=0)
                return patch("verify_owned_enum_app.subprocess.run", side_effect=run)

            boundary = b"A" * app.MAX_CAPTURE
            with invoke():
                default.command("default-exact", ["mock"], root, boundary, stdout=b"")
                with self.assertRaisesRegex(ValueError, "capture exceeds bound"):
                    default.command("default-one-over", ["mock"], root, boundary + b"A")
                text.command("text-exact", ["mock"], root, boundary + b"A", stdout=b"")
                with self.assertRaisesRegex(ValueError, "capture exceeds bound"):
                    text.command("text-one-over", ["mock"], root, boundary + b"AA")
            with invoke(stdout=boundary):
                text.command("stdout-exact", ["mock"], root, stdout=boundary)
            for stream in ("stdout", "stderr"):
                with self.subTest(stream=stream), invoke(**{stream: boundary + b"A"}):
                    with self.assertRaisesRegex(ValueError, "capture exceeds bound"):
                        text.command(stream + "-one-over", ["mock"], root)
            self.assertEqual([row["status"] for row in text.commands],
                             ["passed", "failed", "passed", "failed", "failed"])

    def test_strict_decoding_precedes_all_output_and_only_changes_line_endings(self):
        self.assertEqual(app.expected(b"\xef\xbb\xbfA\r\nB\rC\n\x00"),
                         (0, b"\xef\xbb\xbfA\nB\nC\n\x00"))
        self.assertEqual(app.expected(b"valid\r\n" * 2000 + b"\xff"), (65, b""))
        for raw in (b"\xc0\x80", b"\xe0\x80\x80", b"\xed\xa0\x80", b"\xf0\x80\x80\x80",
                    b"\xf4\x90\x80\x80", b"\xf5\x80\x80\x80", b"\xe2\x82"):
            with self.subTest(raw=raw):
                self.assertEqual(app.expected(raw), (65, b""))
        for value in (0, 0xFEFF, 0xFDD0, 0xFFFF, 0x10FFFF):
            raw = chr(value).encode()
            self.assertEqual(app.expected(raw), (0, raw))

    def test_core_roster_has_every_octet_and_real_read_boundary_cases(self):
        by_name = dict(app.CASES)
        self.assertEqual(len(by_name), len(app.CASES))
        self.assertEqual(len({raw for _, raw in app.CASES}), len(app.CASES))
        self.assertTrue({bytes((value,)) for value in range(256)} <= set(by_name.values()))
        self.assertEqual(len(by_name["ascii-length-65536"]), 65536)
        self.assertEqual(app.expected(by_name["split-scalar-1023"])[0], 0)
        self.assertEqual(app.expected(by_name["late-invalid-65536"]), (65, b""))
        self.assertGreater(len(app.expected(app.LONG_INPUT)[1]), 4096)

    def test_complete_native_corpus_contains_every_unicode_scalar_once_in_order(self):
        count, previous = 0, -1
        for _, payload in app.unicode_chunks():
            self.assertLessEqual(len(payload), 65536)
            for scalar in payload.decode("utf-8", errors="strict"):
                value = ord(scalar)
                wanted = previous + 1
                if wanted == 0xD800:
                    wanted = 0xE000
                self.assertEqual(value, wanted)
                previous = value
                count += 1
        self.assertEqual((count, previous), (1112064, 0x10FFFF))

    def test_lock_oracle_preserves_both_members_shared_external_library_and_exact_sources(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            for path in (app.APP, app.LIBRARY):
                shutil.copytree(app.ROOT / path, root / path, ignore=shutil.ignore_patterns(".oxid", "oxid.lock"))
            project = root / app.APP
            ids = {location: app.identity(location) for location in app.LOCATIONS}
            packages = []
            for location in app.LOCATIONS:
                manifest = project / location / "oxid.toml"
                metadata = tomllib.loads(manifest.read_text())["project"]
                entry = "src/lib.ox" if location == app.LOCATIONS[2] else "src/main.ox"
                packages.append({"id": ids[location], "path": location, "name": metadata["name"],
                    "version": metadata["version"], "edition": "typed-preview", "entry": entry,
                    "manifest": app.digest(manifest), "sources": app.reference_source_checksum(project, location, entry)
                    if location == app.LOCATIONS[2] else "root"})
            valid = {"version": 3, "kind": "typed-workspace-v1", "manifest": app.digest(project / "oxid.toml"),
                     "member": [{"package": ids[p]} for p in sorted(app.LOCATIONS[:2], key=ids.__getitem__)],
                     "package": sorted(packages, key=lambda p: p["id"]),
                     "dependency": sorted([{"owner": ids[p], "alias": "text", "package": ids[app.LOCATIONS[2]]}
                                           for p in app.LOCATIONS[:2]], key=lambda p: p["owner"])}
            self.assertEqual(app.inspect_lock(project, valid), valid)
            self.assertEqual(len(app.lock_controls(project, valid)), 6)
            unknown = copy.deepcopy(valid)
            unknown["future"] = True
            with self.assertRaises(ValueError):
                app.inspect_lock(project, unknown)
            library = project / app.LOCATIONS[2] / "src/lib.ox"
            library.write_bytes(library.read_bytes() + b"\n// Changed bytes.\n")
            with self.assertRaisesRegex(ValueError, "source identity"):
                app.inspect_lock(project, valid)


if __name__ == "__main__":
    unittest.main()
