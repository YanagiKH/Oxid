"""Negative controls for the separate CI sample and long-load reports."""
from pathlib import Path
import sys
import tempfile
import unittest

if sys.platform.startswith("linux"):
    import verify_counter_endurance as counter


def fixture():
    metrics = dict(reads=14, updates=5, conflicts=3, busy=0, timeouts=0,
                   active=1, peak=8, db_active=0, db_peak=4, db_waits=2)
    samples = [dict(elapsed_seconds=t, file_descriptors=10, resident_kib=8000, threads=5,
                    metrics=dict(metrics, reads=t, updates=t//2)) for t in (2, 4, 6, 8, 10)]
    return dict(binary_sha256="a"*64, storage="sqlite", client_tls="OpenSSL 3",
                requested_seconds=12, elapsed_seconds=12.0, sample_interval_seconds=2,
                clients=8, readers=3, request_rate_limit=120,
                started="2026-01-01T00:00:00+00:00", finished="2026-01-01T00:00:13+00:00",
                requests=20, reads=12, updates=5, conflicts=3, requests_per_second=20/12,
                latency_histogram_upper_ms={"1": 10, "2": 9, "3": 1},
                latency_upper_ms={"50": 1, "95": 2, "99": 3, "100": 3},
                server_metrics=metrics, samples=samples, verified_after_restart=5,
                sqlite=dict(integrity="ok", rows=1, value=5, file_bytes=4096, sha256="b"*64))


@unittest.skipUnless(sys.platform.startswith("linux"), "Linux service metrics")
class EnduranceTests(unittest.TestCase):
    def test_short_run_cannot_qualify_for_endurance(self):
        data = fixture()
        self.assertEqual(counter.verify_load(data, "a"*64, sample=True)["threads"], 5)
        with self.assertRaises(ValueError):
            counter.verify_load(data, "a"*64, sample=False)
        data.update(requested_seconds=counter.DURATION, sample_interval_seconds=300)
        with self.assertRaises(ValueError):
            counter.verify_load(data, "a"*64, sample=False)
        data["elapsed_seconds"] = counter.DURATION
        data["requests_per_second"] = data["requests"]/counter.DURATION
        with self.assertRaisesRegex(ValueError, "missing final observations"):
            counter.verify_load(data, "a"*64, sample=False)

    def test_mismatched_binary_counts_latency_or_database_are_rejected(self):
        for path, value in [
            (("binary_sha256",), "b"*64), (("clients",), 7), (("storage",), "file"),
            (("readers",), 0), (("elapsed_seconds",), float("nan")),
            (("verified_after_restart",), 4), (("sqlite", "integrity"), "error"),
            (("sqlite", "rows"), True), (("sqlite", "value"), 6),
            (("requests",), 19), (("requests_per_second",), 2),
            (("latency_upper_ms", "95"), 3), (("latency_histogram_upper_ms", "2"), 8),
            (("server_metrics", "updates"), 6), (("server_metrics", "db_active"), 1),
            (("server_metrics", "timeouts"), 1), (("samples",), []),
            (("samples", 1, "metrics", "busy"), 1), (("samples", 1, "metrics", "updates"), 1),
            (("samples", 1, "metrics", "db_waits"), 0), (("samples", 1, "elapsed_seconds"), 2),
            (("samples", 1, "file_descriptors"), 0), (("samples", 1, "threads"), -1),
        ]:
            with self.subTest(path=path):
                data = fixture()
                obj = data
                for key in path[:-1]:
                    obj = obj[key]
                obj[path[-1]] = value
                with self.assertRaises(ValueError):
                    counter.verify_load(data, "a"*64, sample=True)

    def test_replacing_a_tested_binary_or_omitting_recovery_is_rejected(self):
        import json
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            compiler = root / "oxid"
            compiler.write_bytes(b"compiler")
            archive = root / "counter-service.oxpkg.tar"
            archive.write_bytes(b"package")
            report = dict(compiler_sha256=counter.digest(compiler), archive_sha256=counter.digest(archive))
            for profile in ("dev", "release"):
                (root / profile).mkdir()
                program = root / profile / "counter-service"
                program.write_bytes(profile.encode())
                report[profile] = dict(binary_sha256=counter.digest(program),
                                       cases=sorted(counter.FAILURE_CASES))
            evidence = root / "result.json"
            evidence.write_text(json.dumps(report))
            self.assertEqual(counter.verify_build(root, compiler), report)
            program.write_bytes(b"changed")
            with self.assertRaises(ValueError):
                counter.verify_build(root, compiler)
            program.write_bytes(b"release")
            report["release"]["cases"].remove("sqlite-kill-during-update")
            evidence.write_text(json.dumps(report))
            with self.assertRaises(ValueError):
                counter.verify_build(root, compiler)
