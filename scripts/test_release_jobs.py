"""Exercise the release job contract without requesting GitHub credentials."""
from contextlib import redirect_stderr, redirect_stdout
from copy import deepcopy
import io
import json
import os
from pathlib import Path
from tempfile import TemporaryDirectory
import unittest
from unittest.mock import patch

import verify_release_jobs as gate


def step(name, conclusion="success"):
    return {"name": name, "status": "completed", "conclusion": conclusion}


def fixture(tagged=True):
    identity = {"run_id": 123, "attempt": 2, "commit": "1" * 40,
                "ref": "refs/tags/v0.9.0" if tagged else "refs/heads/KH/test"}
    repo = {"full_name": "YanagiKH/Oxid"}
    run = {"repository": repo, "head_repository": dict(repo), "path": ".github/workflows/release.yml",
           "id": 123, "run_attempt": 2, "head_sha": identity["commit"],
           "head_branch": "v0.9.0" if tagged else "KH/test", "status": "in_progress",
           "conclusion": None, "event": "push" if tagged else "workflow_dispatch"}
    jobs = []
    for number, (name, (host, checks)) in enumerate(gate.requirements(tagged).items(), 100):
        jobs.append({"id": number, "run_id": 123, "run_attempt": 2, "head_sha": identity["commit"],
                     "status": "completed", "conclusion": "success", "name": name, "labels": [host],
                     "steps": [step("Set up job")] + [step(check) for check in checks]})
    return identity, run, jobs


class ReleaseJobs(unittest.TestCase):
    def test_contract_matches_current_workflow_steps_and_hosts(self):
        source = Path(__file__).resolve().parents[1] / ".github/workflows"
        workflows = "\n".join((source / name).read_text(encoding="utf-8")
                              for name in ("ci.yml", "python-native.yml", "release.yml"))
        checks = gate.requirements(True)
        self.assertEqual(len(checks), 60)
        self.assertEqual({host for host, steps in checks.values() if gate.INSTALL in steps},
                         {"ubuntu-latest", "ubuntu-24.04-arm", "macos-15", "macos-15-intel", "windows-2022"})
        self.assertEqual({host for host, steps in checks.values() if gate.TLS in steps},
                         {"ubuntu-latest", "ubuntu-24.04-arm"})
        for label, steps in checks.values():
            self.assertIn(label, workflows)
            for name in steps:
                self.assertIn("- name: " + name + "\n", workflows)

    def test_all_required_jobs_and_steps_are_individually_required(self):
        identity, run, jobs = fixture()
        report = gate.verify(run, list(reversed(jobs)), **identity)
        self.assertEqual(len(report["jobs"]), 60)
        for i, job in enumerate(jobs):
            with self.subTest(job=job["name"]):
                with self.assertRaisesRegex(ValueError, "missing prerequisite"):
                    gate.verify(run, jobs[:i] + jobs[i+1:], **identity)
            for item in job["steps"][1:]:
                with self.subTest(job=job["name"], step=item["name"]):
                    item["conclusion"] = "skipped"
                    with self.assertRaises(ValueError):
                        gate.verify(run, jobs, **identity)
                    item["conclusion"] = "success"

    def test_only_applicable_platform_and_tag_checks_are_required(self):
        identity, run, jobs = fixture(False)
        ready = next(job for job in jobs if job["name"] == gate.READY)
        ready["steps"].append(step("Enforce tagged release readiness", "skipped"))
        linux = next(job for job in jobs if job["name"].endswith("compiler tests (ubuntu-latest)"))
        linux["steps"].append(step("Verify Windows installer and recovery", "skipped"))
        report = gate.verify(run, jobs + [{"name": "Package linux", "status": "queued"}], **identity)
        self.assertEqual(report["ref"], "refs/heads/KH/test")
        self.assertNotIn("Verify Windows installer and recovery", report["jobs"][linux["name"]]["steps"])
        linux["steps"].append(step("Run native checks", "skipped"))
        with self.assertRaisesRegex(ValueError, "unexpected skipped"):
            gate.verify(run, jobs, **identity)
        linux["steps"].pop()
        with self.assertRaises(ValueError):
            gate.verify(dict(run, event="push"), jobs, **identity)
        with self.assertRaises(ValueError):
            gate.verify(run, jobs, **dict(identity, ref="refs/tags/KH/test"))

    def test_wrong_workflow_ref_attempt_or_inactive_run_fails(self):
        identity, run, jobs = fixture()
        for key, value in (("repository", {"full_name": "other/Oxid"}),
                           ("head_repository", {"full_name": "other/Oxid"}),
                           ("path", ".github/workflows/ci.yml"), ("id", 124), ("run_attempt", 1),
                           ("head_branch", "v0.8.0"), ("head_sha", "2" * 40), ("event", "pull_request"),
                           ("status", "queued"), ("conclusion", "failure")):
            with self.subTest(key=key), self.assertRaises(ValueError):
                gate.verify(dict(run, **{key: value}), jobs, **identity)
        for key, value in (("ref", "v1"), ("ref", "refs/tags/v1\n"), ("commit", "abc"),
                           ("attempt", 0), ("run_id", True)):
            with self.subTest(key=key), self.assertRaises(ValueError):
                gate.verify(run, jobs, **dict(identity, **{key: value}))

    def test_failed_unexpected_duplicate_or_stale_checks_fail(self):
        identity, run, jobs = fixture()
        for key, value in (("status", "queued"), ("conclusion", "skipped"), ("conclusion", "failure"),
                           ("head_sha", "0"*40), ("run_id", 999), ("run_attempt", 1),
                           ("name", gate.CI + "unknown"), ("id", jobs[1]["id"]), ("labels", ["macos-15"]),
                           ("steps", []), ("steps", [step("Set up job")]),
                           ("steps", jobs[0]["steps"] + [step("Report technical release readiness")]),
                           ("steps", jobs[0]["steps"] + [step("suppressed error", "failure")])):
            with self.subTest(key=key, value=value), self.assertRaises(ValueError):
                gate.verify(run, [dict(jobs[0], **{key: value})] + jobs[1:], **identity)
        with self.assertRaisesRegex(ValueError, "duplicate prerequisite"):
            gate.verify(run, jobs + [dict(jobs[0], id=1)], **identity)

    def test_attempt_api_pagination_and_count_consistency(self):
        identity, run, jobs = fixture()
        first = {"total_count": 101, "jobs": [{"name": "Other"}] * 41 + jobs[:-1]}
        last = {"total_count": 101, "jobs": jobs[-1:]}
        with patch.object(gate, "fetch", side_effect=[run, first, last]) as fetch:
            self.assertEqual(len(gate.collect(**identity)["jobs"]), 60)
            self.assertEqual([c.args[0] for c in fetch.call_args_list], [
                "123/attempts/2", "123/attempts/2/jobs?per_page=100&page=1",
                "123/attempts/2/jobs?per_page=100&page=2"])
        for batch in (dict(last, total_count=102), dict(last, jobs=[]), dict(last, jobs=jobs)):
            with patch.object(gate, "fetch", side_effect=[run, first, batch]), self.assertRaises(ValueError):
                gate.collect(**identity)

    def test_cli_only_creates_a_new_report_on_complete_success(self):
        identity, run, jobs = fixture()
        with TemporaryDirectory() as temp, redirect_stdout(io.StringIO()), redirect_stderr(io.StringIO()):
            env = {"GITHUB_REPOSITORY": gate.REPOSITORY, "GITHUB_RUN_ID": "123", "GITHUB_RUN_ATTEMPT": "2",
                   "GITHUB_SHA": identity["commit"], "GITHUB_REF": identity["ref"], "RUNNER_TEMP": temp}
            path = Path(temp) / "release-jobs.json"
            responses = [run, {"total_count": 60, "jobs": jobs}]
            invalid = deepcopy(responses)
            invalid[1]["jobs"][0]["conclusion"] = "failure"
            with patch.dict(os.environ, env), patch.object(gate, "fetch", side_effect=invalid + responses * 2):
                self.assertEqual(gate.main(), 1)
                self.assertFalse(path.exists())
                self.assertEqual(gate.main(), 0)
                report = json.loads(path.read_text(encoding="utf-8"))
                self.assertEqual(report["jobs"][gate.PYTHON]["runner"], "ubuntu-latest")
                self.assertEqual(gate.main(), 1)
                self.assertEqual(json.loads(path.read_text(encoding="utf-8")), report)


if __name__ == "__main__":
    unittest.main()
