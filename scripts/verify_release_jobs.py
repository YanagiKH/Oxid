#!/usr/bin/env python3
"""Check the release run's prerequisite jobs before building distribution archives."""
from __future__ import annotations

import json
import os
from pathlib import Path
import re
import subprocess
import sys

REPOSITORY = "YanagiKH/Oxid"
WORKFLOW = ".github/workflows/release.yml"
READY = "Verify release version and technical readiness"
CI = "verify / "
PYTHON = "verify-python-native / CPython 3.12 Linux x86_64 wheel and sdist"
HISTORY = CI + "Historical certificates (9ff8ef9; not current-source evidence) / "
LINUX = "ubuntu-latest"
ARM = "ubuntu-24.04-arm"
MAC = "macos-15"
INTEL = "macos-15-intel"
WINDOWS = "windows-latest"
INSTALL = "Install and run a release archive on this host"
HTTP = "Verify concurrent HTTP requests, shutdown and recovery"
TLS = "Check TLS clients against trusted and invalid servers"


def requirements(tagged: bool) -> dict[str, tuple[str, tuple[str, ...]]]:
    """Keep the release contract independent of the jobs returned by GitHub."""
    readiness = ("Report technical release readiness",)
    if tagged:
        readiness += ("Enforce tagged release readiness",)
    jobs = {
        READY: (LINUX, readiness),
        PYTHON: (LINUX, ("Build both current compiler profiles", "Verify Python package controls",
                          "Verify real wheel sdist installation and native calls")),
        CI + "Current source quality and project verification": (LINUX, (
            "Check current formatting and lint",
            "Run all current Rust and public CLI regressions",
            "Test current qualification and release controls",
            "Run retained semantic and resource assertions on current sources",
            "Verify current optimized compiler and repository programs",
            "Verify current source installation",
        )),
        CI + "Current workflow and metadata audit": (LINUX, (
            "Validate all workflow YAML", "Validate package metadata")),
        CI + "Current compiler demonstration artifact equivalence": (LINUX, ()),
        CI + "Current Windows MSVC x64 scalar native programs": ("windows-2022", (
            INSTALL, "Verify Windows binary file programs",
            "Verify Windows libraries from C, Rust and Python",
            "Verify PE execution, publication and standalone deployment")),
        CI + "Current native project and source-free regression tests": (LINUX, (
            INSTALL, HTTP, TLS, "Run public native tests in both compiler profiles",
            "Verify optimized native builds, cache selection and deployment",
            "Verify native CPU training, gradients and checkpoint recovery",
            "Verify returning native libraries from C Rust and Python",
            "Verify the Oxid-authored scalar compiler")),
        CI + "Current native numeric and package conformance": (LINUX, (
            "Verify real package application and source-free deployment",
            "Verify private registry publication offline builds and deployment")),
        CI + "Current Linux ARM64 native programs": (ARM, (
            INSTALL, HTTP, TLS, "Verify native ARM64 builds and source-free execution",
            "Run the Oxid-authored compiler and its Linux ARM64 programs")),
    }
    for host in (LINUX, ARM, MAC, INTEL, WINDOWS):
        steps = ("Build and test current compiler", "Verify current typed formatter",
                 "Exercise current benchmark reporting")
        if host == WINDOWS:
            steps += ("Stage Windows compiler checks on local NTFS", "Verify Windows installer and recovery",
                      "Verify source loading on a local ReFS volume")
        jobs[CI + f"Current compiler tests ({host})"] = (host, steps)
    for host in (MAC, INTEL):
        jobs[CI + f"Current macOS native ({host})"] = (host, (
            INSTALL, HTTP, "Verify Mach-O execution and deployment",
            "Run C Rust and Python clients against relocated macOS libraries"))
    for name in (
        "ByteBuf", "Hosted", "Buffer-transfer", "Byte-string", "ARM64 host-test",
        "Vector and Copy", "Qualified completion", "Copy debug", "Windows native",
        "Record-field", "File seek", "Scalar library", "Registry", "Owned-record vector",
        "Owned-text", "Offline-export", "Enum-vector", "Generic-vector", "Windows package",
    ):
        jobs[CI + name + " source-policy controls on their frozen predecessor"] = (LINUX, ())
    jobs[CI + "Windows setup source-policy controls on their frozen successor"] = (LINUX, ())
    # These jobs validate historical inputs. They cannot substitute for a current host.
    for name in (
        "Workflow and metadata audit", "Source-scale lexical component (ordinary debug and release)",
        "Full repository verification", "Explicit local HIR producers (ordinary debug and release)",
        "Experimental LLVM scalar native (Linux x86_64)",
        "Cross-platform serialized-AST artifact equivalence", "unit4-integration-join",
        "Unit4 mandatory four-host qualification join",
    ):
        jobs[HISTORY + name] = (LINUX, ())
    for host, label in (("Linux x86_64", LINUX), ("macOS x86_64", INTEL),
                        ("macOS arm64", MAC), ("Windows x86_64", WINDOWS)):
        jobs[HISTORY + host + " runtime"] = (label, ())
        for subset in ("remaining-controls", "comparison-seal"):
            jobs[HISTORY + f"Unit4 controls ({host} / {subset})"] = (label, ())
        jobs[HISTORY + f"Unit4 current typed-project qualification ({host})"] = (label, ())
    return jobs


def optional_steps(name, label, tagged):
    if name == READY and not tagged:
        return {"Enforce tagged release readiness"}
    if name.startswith(CI + "Current compiler tests (") and label != WINDOWS:
        return {"Stage Windows compiler checks on local NTFS", "Verify Windows installer and recovery",
                "Verify source loading on a local ReFS volume"}
    if name == HISTORY + "Experimental LLVM scalar native (Linux x86_64)":
        return {"Surface bounded native build failure details"}
    if name.startswith(HISTORY + "Unit4 current typed-project qualification ("):
        if label == WINDOWS:
            return {"Execute ordinary, lifecycle and actual no-native trap gates"}
        return {"Execute Windows gates with the native toolchain search path"}
    return set()


def require(ok, message):
    if not ok:
        raise ValueError(message)


def verify(run, jobs, *, run_id, attempt, commit, ref):
    require(type(run_id) is int and run_id > 0 and type(attempt) is int and attempt > 0,
            "invalid run identity")
    require(re.fullmatch(r"[0-9a-f]{40}", commit), "invalid release commit")
    require(re.fullmatch(r"refs/(heads|tags)/[^\x00-\x20\x7f]+", ref), "invalid release ref")
    tagged = ref.startswith("refs/tags/")
    require(run["repository"]["full_name"] == REPOSITORY
            and run["head_repository"]["full_name"] == REPOSITORY
            and run["path"] == WORKFLOW, "wrong release workflow or repository")
    require(type(run["id"]) is int and type(run["run_attempt"]) is int
            and run["id"] == run_id and run["run_attempt"] == attempt
            and run["head_sha"] == commit and run["head_branch"] == ref.split("/", 2)[2],
            "run, attempt, ref or commit mismatch")
    require(run["event"] == "workflow_dispatch" or (tagged and run["event"] == "push"),
            "expected release dispatch or tag push")
    require((run["status"], run["conclusion"]) in (("in_progress", None), ("completed", "success")),
            "release workflow failed or inactive")
    expected = requirements(tagged)
    found = {}
    ids = set()
    for job in jobs:
        name = job["name"]
        require(isinstance(name, str) and name, "invalid job name")
        if name != READY and not name.startswith((CI, "verify-python-native / ")):
            continue
        require(name in expected, f"unrecognized prerequisite job {name}")
        require(name not in found, f"duplicate prerequisite job {name}")
        require(type(job["id"]) is int and job["id"] > 0 and job["id"] not in ids,
                f"missing or duplicate job id for {name}")
        ids.add(job["id"])
        require(type(job["run_id"]) is int and type(job["run_attempt"]) is int
                and job["run_id"] == run_id and job["run_attempt"] == attempt
                and job["head_sha"] == commit, f"stale prerequisite job {name}")
        require(job["status"] == "completed" and job["conclusion"] == "success",
                f"incomplete or unsuccessful job {name}")
        label, required = expected[name]
        require(job["labels"] == [label], f"wrong host for {name}")
        steps = job["steps"]
        require(isinstance(steps, list) and steps and all(
            step["status"] == "completed" and step["conclusion"] in ("success", "skipped")
            for step in steps), f"unsuccessful step in {name}")
        skipped = [step["name"] for step in steps if step["conclusion"] == "skipped"]
        require(set(skipped) <= optional_steps(name, label, tagged),
                f"unexpected skipped step in {name}: {skipped}")
        passed = [step["name"] for step in steps if step["conclusion"] == "success"]
        require(passed, f"no successful steps in {name}")
        for check in required:
            require(passed.count(check) == 1 and sum(s["name"] == check for s in steps) == 1,
                    f"required step missing, skipped or repeated in {name}: {check}")
        found[name] = {"id": job["id"], "runner": label, "steps": passed}
    missing = sorted(set(expected) - set(found))
    require(not missing, "missing prerequisite jobs: " + ", ".join(missing))
    return {"repository": REPOSITORY, "workflow": WORKFLOW, "run_id": run_id,
            "run_attempt": attempt, "commit": commit, "ref": ref, "jobs": found}


def fetch(path):
    result = subprocess.run(["gh", "api", f"repos/{REPOSITORY}/actions/runs/{path}"],
                            check=True, capture_output=True, timeout=60)
    return json.loads(result.stdout)


def collect(run_id, attempt, commit, ref):
    path = f"{run_id}/attempts/{attempt}"
    run = fetch(path)
    jobs = []
    page = 1
    total = None
    while True:
        response = fetch(f"{path}/jobs?per_page=100&page={page}")
        if total is None:
            total = response["total_count"]
        batch = response["jobs"]
        require(type(total) is int and 0 < total <= 1000 and total == response["total_count"]
                and isinstance(batch, list) and len(batch) == min(100, total - len(jobs)),
                "incomplete or changing release job list")
        jobs.extend(batch)
        if len(jobs) == total:
            break
        page += 1
    return verify(run, jobs, run_id=run_id, attempt=attempt, commit=commit, ref=ref)


def main():
    try:
        require(os.environ["GITHUB_REPOSITORY"] == REPOSITORY, "unexpected repository")
        report = collect(int(os.environ["GITHUB_RUN_ID"]), int(os.environ["GITHUB_RUN_ATTEMPT"]),
                         os.environ["GITHUB_SHA"], os.environ["GITHUB_REF"])
        path = Path(os.environ["RUNNER_TEMP"]) / "release-jobs.json"
        with path.open("x", encoding="utf-8") as output:
            json.dump(report, output, indent=2, sort_keys=True)
            output.write("\n")
    except (OSError, KeyError, TypeError, ValueError, subprocess.SubprocessError) as exc:
        print(f"Release checks failed: {exc}", file=sys.stderr)
        return 1
    print(f"Verified {len(report['jobs'])} prerequisite jobs for {report['commit']}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
