#!/usr/bin/env python3
"""Compare native time to the same training loss for fixed streaming workloads."""
from __future__ import annotations

import argparse
import json
import os
from pathlib import Path
import platform
import shutil
import statistics
import struct
import subprocess
import sys
import tempfile
import time

from benchmark_utf8_application import (
    MIN_BUDGET_SAMPLES, RSS_SAMPLES, checked, digest, evaluate_workloads, measure, measure_rss,
    record_confidence_intervals,
)
from data_pipeline_verification import STREAMING_TRAINING_SOURCES
import streaming_training_oracle as oracle

ROOT = Path(__file__).resolve().parents[1]
APP = Path("apps/streaming-training")
REFERENCE = ROOT / APP / "benchmark/reference.rs"

def rows(count):
    return [oracle.SHUFFLE_ROWS[index % len(oracle.SHUFFLE_ROWS)] for index in range(count)]


WORKLOADS = {
    "sample": (oracle.SAMPLE, 100, 4, "0.02"),
    "short-final-batch": (rows(257), 25, 17, "0.02"),
    "buffered-stream": (rows(4099), 25, 64, "0.015"),
}


def prepare(work, compiler, rustc, environment):
    for relative in STREAMING_TRAINING_SOURCES:
        shutil.copytree(ROOT / relative, work / relative, ignore=shutil.ignore_patterns(".oxid", "oxid.lock"))
    project = work / APP
    checked([compiler, "lock", "--offline"], project, environment)
    checked([compiler, "build", "--profile=release", "--frozen"], project, environment)
    oxid = work / "oxid-trainer"
    rust = work / "rust-trainer"
    shutil.copy2(project / ".oxid/bin/streaming-training", oxid)
    checked([rustc, "--edition=2024", "-C", "opt-level=2", "-D", "warnings",
             REFERENCE, "-o", rust], work, environment)
    report = {
        "schema_version": 1,
        "system": platform.platform(),
        "architecture": platform.machine(),
        "oxid_version": checked([compiler, "--version"], work, environment),
        "rustc_version": checked([rustc, "--version", "--verbose"], work, environment),
        "oxid_compiler_sha256": digest(compiler),
        "program_sha256": {"oxid": digest(oxid), "rust": digest(rust)},
        "workspace_lock_sha256": digest(project / "oxid.lock"),
        "rust_source_sha256": digest(REFERENCE),
        "oxid_source_sha256": {
            path.relative_to(work).as_posix(): digest(path)
            for path in sorted((work / "apps").rglob("*"))
            if path.is_file() and ".oxid" not in path.relative_to(work).parts and path.suffix in {".ox", ".toml"}
        },
    }
    shutil.rmtree(work / "apps")
    return oxid, rust, report


def commands(programs, dataset, limit, batch, target, prefetch=False):
    oxid, rust = programs
    options = ["--prefetch"] if prefetch else []
    return {
        "oxid": [oxid, dataset, str(limit), str(batch), *options, "--target-loss", target],
        "rust": [rust, dataset, str(limit), str(batch), target],
    }


def preflight(work, programs, prefetch=False):
    path = work / "invalid.oxds"
    sample = oracle.encode(oracle.SAMPLE)
    controls = {"missing": None, "truncated": sample[:-1], "extra-byte": sample+b"x",
                "nonfinite": sample[:24] + struct.pack("<d", float("inf")) + sample[32:]}
    for name, body in controls.items():
        if body is not None:
            path.write_bytes(body)
        for language, command in commands(programs, path, 3, 4, "0.02", prefetch).items():
            result = subprocess.run(command, cwd=work, env={}, capture_output=True, timeout=20)
            if result.returncode != 1 or b"Final MSE:" in result.stdout:
                raise ValueError(f"{language} did not reject {name}")
    return list(controls)


def compare(work, programs, rounds, timer, prefetch=False, rss_rounds=RSS_SAMPLES):
    report = {}
    nothing = Path(os.devnull)
    for name, (examples, maximum, batch, goal) in WORKLOADS.items():
        dataset = work / f"{name}.oxds"
        dataset.write_bytes(oracle.encode(examples))
        goal_value = float(goal)
        for reached in range(maximum + 1):
            expected = oracle.train(examples, reached, batch)
            if expected[1] <= goal_value:
                break
        else:
            raise ValueError(f"the reference objective is not reachable in {name}")
        variants = commands(programs, dataset, maximum, batch, goal, prefetch)
        summaries = {}
        for language, command in variants.items():
            completed = subprocess.run(command, cwd=work, env={}, capture_output=True, timeout=90)
            if completed.returncode or completed.stderr:
                raise ValueError(f"{language} failed {name}: {completed.stdout!r} {completed.stderr!r}")
            oracle.check_summary(completed.stdout, examples, reached, batch)
            summaries[language] = completed.stdout.decode()
        values = {language: [] for language in variants}
        for round_index in range(rounds):
            for language in variants if round_index % 2 == 0 else reversed(variants):
                values[language].append(measure(variants[language], work, nothing, nothing))
        rss = {language: [] for language in variants}
        for round_index in range(rss_rounds):
            for language in variants if round_index % 2 == 0 else reversed(variants):
                rss[language].append(measure_rss(timer, variants[language], work, nothing))
        peaks = {language: max(values) for language, values in rss.items()}
        medians = {language: statistics.median(series) for language, series in values.items()}
        report[name] = {
            "rows": len(examples), "batch_size": batch, "maximum_epochs": maximum,
            "target_loss": goal_value, "epochs_to_target": reached,
            "dataset_sha256": digest(dataset), "summaries": summaries,
            "analytic_initial_loss": expected[0], "analytic_final_loss": expected[1],
            "times_ns": values, "median_ns": medians,
            "oxid_over_rust": medians["oxid"] / medians["rust"],
            "rss_samples_bytes": rss, "peak_rss_bytes": peaks,
            "peak_rss_oxid_over_rust": peaks["oxid"] / peaks["rust"],
        }
    return report


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--oxid", type=Path, required=True)
    parser.add_argument("--llvm-bin", type=Path, required=True)
    parser.add_argument("--time-bin", type=Path, default=Path("/usr/bin/time"))
    parser.add_argument("--rustc", type=Path, default=Path(shutil.which("rustc") or "rustc"))
    parser.add_argument("--output", type=Path, required=True)
    parser.add_argument("--rounds", type=int, default=MIN_BUDGET_SAMPLES)
    parser.add_argument("--prefetch", action="store_true", help="read ahead in the Oxid trainer")
    parser.add_argument("--check-budget", action="store_true",
                        help="check time and peak memory against Rust for every training workload")
    args = parser.parse_args()
    if args.check_budget and args.rounds < MIN_BUDGET_SAMPLES:
        parser.error(f"--check-budget requires at least {MIN_BUDGET_SAMPLES} rounds")
    if args.rounds < 1 or args.output.exists():
        parser.error("rounds must be positive and output must be new")
    try:
        llvm = args.llvm_bin.resolve(strict=True)
        timer = args.time_bin.resolve(strict=True)
        compiler = args.oxid.resolve(strict=True)
        rustc = args.rustc.absolute()
        env = dict(os.environ, OXID_LLVM_BIN=str(llvm))
        with tempfile.TemporaryDirectory(prefix="oxid-training-benchmark-") as temporary:
            work = Path(temporary)
            oxid, rust, report = prepare(work, compiler, rustc, env)
            report["prefetch"] = args.prefetch
            report["failure_controls"] = preflight(work, (oxid, rust), args.prefetch)
            rss_rounds = args.rounds if args.check_budget else RSS_SAMPLES
            report["workloads"] = compare(work, (oxid, rust), args.rounds, timer, args.prefetch, rss_rounds)
            report["drivers"] = {name: digest(ROOT / "scripts" / name) for name in (
                "benchmark_streaming_training.py", "benchmark_utf8_application.py", "streaming_training_oracle.py")}
            report["python_version"] = platform.python_version()
            report["clock_resolution_seconds"] = time.get_clock_info("perf_counter").resolution
            if args.check_budget:
                report["budget"] = evaluate_workloads(report["workloads"], args.rounds, WORKLOADS,
                                                       "Streaming training")
            report["llvm"] = {name: {"version": checked([llvm / name, "--version"], work, env).splitlines()[0],
                                     "sha256": digest(llvm / name)}
                              for name in ("clang", "opt", "ld64.lld" if platform.system() == "Darwin" else "ld.lld")}
            report["time_tool_sha256"] = digest(timer)
            if hasattr(os, "sched_getaffinity"):
                report["cpu_affinity"] = sorted(os.sched_getaffinity(0))
        report["geometric_mean_ratio"] = statistics.geometric_mean(
            result["oxid_over_rust"] for result in report["workloads"].values())
        record_confidence_intervals(report)
        with args.output.open("x", encoding="utf-8") as out:
            json.dump(report, out, indent=2)
            out.write("\n")
    except (OSError, RuntimeError, ValueError, subprocess.TimeoutExpired) as error:
        parser.exit(1, f"Training benchmark failed: {error}\n")
    for name, result in report["workloads"].items():
        print(f"{name} reached target loss in {result['epochs_to_target']} epochs, "
              f"Oxid/Rust time ratio {result['oxid_over_rust']:.3f}")
    if args.check_budget:
        if not report["budget"]["passed"]:
            print("Exceeded " + ", ".join(report["budget"]["violations"]), file=sys.stderr)
            return 1
        print("Streaming training budgets passed")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
