#!/usr/bin/env python3
"""Compare optimized Oxid and Rust UTF-8 streaming on fixed, equal-output inputs."""
from __future__ import annotations

import argparse
from fractions import Fraction
import hashlib
import json
import os
from pathlib import Path
import platform
import random
import re
import shutil
import statistics
import subprocess
import sys
import tempfile
import time


ROOT = Path(__file__).resolve().parents[1]
APP = Path("apps/utf8-normalize")
LIBRARY = Path("packages/utf8_text")
MINIMUM_BYTES = 32 * 1024 * 1024
BOOTSTRAP_DRAWS = 2000
RSS_SAMPLES = 3
MIN_BUDGET_SAMPLES = 30
MEAN_TIME_LIMIT = Fraction(5, 4)
WORKLOAD_TIME_LIMIT = Fraction(2)
PEAK_RSS_LIMIT = Fraction(3, 2)
WORKLOADS = {
    "ascii-log": b"2026-11-25T17:30:00Z INFO worker completed task 42 in 7 ms\n",
    "mixed-newlines": b"A" * 4095 + "\r\n🦀\0雪\r".encode(),
    "multilingual": "繁體中文、こんにちは、γειά σου、مرحبا、🦀\r\n".encode(),
}


# The two streaming implementations read 4 KiB windows. Output from a
# completed window survives a later error, while an invalid window is not sent.
UTF8_CONTROLS = {
    "empty": (b"", 0, b""),
    "split-scalar": (b"A" * 4095 + "🦀\r\n".encode(), 0, b"A" * 4095 + "🦀\n".encode()),
    "split-crlf": (b"A" * 4095 + b"\r\nB", 0, b"A" * 4095 + b"\nB"),
    "incomplete-scalar": (b"valid\r\n\xe2\x82", 65, b"valid\n"),
    "overlong-scalar": (b"valid\r\n\xc0\x80", 65, b""),
    "encoded-surrogate": (b"\xed\xa0\x80", 65, b""),
    "above-unicode-range": (b"\xf4\x90\x80\x80", 65, b""),
    "invalid-after-completed-window": (b"A" * 4095 + b"\r\nvalid\xff", 65, b"A" * 4095 + b"\n"),
    "invalid-continuation-across-window": (b"A" * 4095 + b"\xe2x", 65, b"A" * 4095),
}


def digest(path: Path) -> str:
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def checked(command: list, cwd: Path, env: dict) -> str:
    result = subprocess.run(command, cwd=cwd, env=env, capture_output=True, timeout=180)
    if result.returncode:
        raise RuntimeError((result.stderr or result.stdout).decode("utf-8", errors="replace"))
    return result.stdout.decode("utf-8").strip()


def prepare(work: Path, oxid: Path, rustc: Path, env: dict) -> tuple[dict, dict]:
    for path in (APP, LIBRARY):
        shutil.copytree(ROOT / path, work / path, ignore=shutil.ignore_patterns(".oxid", "oxid.lock"))
    project = work / APP
    checked([oxid, "lock", "--offline"], project, env)
    checked([oxid, "build", "-p", "app", "--profile=release", "--frozen"], project, env)
    binary = project / "app/.oxid/bin/utf8-normalize"
    reference = project / "benchmark/reference.rs"
    rust = work / "reference"
    checked([rustc, "--edition=2024", "-C", "opt-level=2", reference, "-o", rust], work, env)
    inputs = sorted(file for root in (APP, LIBRARY) for file in (work / root).rglob("*")
                    if file.is_file() and ".oxid" not in file.relative_to(work).parts
                    and file.suffix in (".ox", ".rs", ".toml"))
    llvm = Path(env["OXID_LLVM_BIN"])
    linker = "ld64.lld" if platform.system() == "Darwin" else "ld.lld"
    tools = {name: {"version": checked([llvm / name, "--version"], work, env).splitlines()[0],
                    "sha256": digest(llvm / name)}
             for name in ("clang", "opt", linker)}
    report = {
        "system": platform.platform(), "arch": platform.machine(),
        "oxid_version": checked([oxid, "--version"], work, env),
        "rustc_version": checked([rustc, "--version", "--verbose"], work, env),
        "oxid_compiler_sha256": digest(oxid), "llvm": tools,
        "executables": {"oxid": digest(binary), "rust": digest(rust)},
        "source_sha256": {file.relative_to(work).as_posix(): digest(file) for file in inputs},
        "workspace_lock_sha256": digest(project / "oxid.lock"),
    }
    return {"oxid": [binary, "--stream"], "rust": [rust]}, report


def fixture(path: Path, sample: bytes) -> str:
    repeats = MINIMUM_BYTES // len(sample) + 1
    normalized = sample.replace(b"\r\n", b"\n").replace(b"\r", b"\n")
    blocks, remaining = divmod(repeats, 512)
    raw_block, normalized_block = sample * 512, normalized * 512
    expected = hashlib.sha256()
    with path.open("wb") as stream:
        for _ in range(blocks):
            stream.write(raw_block)
            expected.update(normalized_block)
        stream.write(sample * remaining)
        expected.update(normalized * remaining)
    return expected.hexdigest()


def measure(command: list, work: Path, source: Path, sink: Path) -> int:
    with source.open("rb") as stdin, sink.open("wb") as stdout:
        start = time.perf_counter_ns()
        result = subprocess.run(command, cwd=work, env={}, stdin=stdin, stdout=stdout,
                                stderr=subprocess.PIPE, timeout=120)
        elapsed = time.perf_counter_ns() - start
    if result.returncode or result.stderr:
        raise RuntimeError(f"{command[0].name} exited with {result.returncode}: {result.stderr!r}")
    return elapsed


def rss_bytes(report: bytes, system: str) -> int:
    if system == "Linux":
        match = re.fullmatch(rb"([0-9]+)", report.strip())
        matches = [match[1]] if match else []
        scale = 1024
    elif system == "Darwin":
        matches = re.findall(rb"^\s*([0-9]+)\s+maximum resident set size\s*$", report, re.MULTILINE)
        scale = 1
    else:
        raise ValueError(f"peak RSS measurement is unavailable on {system}")
    if len(matches) != 1 or int(matches[0]) == 0:
        raise ValueError(f"could not read peak RSS from {system} time output: {report!r}")
    return int(matches[0]) * scale


def measure_rss(timer: Path, command: list, work: Path, source: Path) -> int:
    system = platform.system()
    flags = {"Linux": ["--format=%M"], "Darwin": ["-l"]}.get(system)
    if flags is None:
        raise ValueError(f"peak RSS measurement is unavailable on {system}")
    with source.open("rb") as stdin:
        result = subprocess.run([timer, *flags, *command], cwd=work, env={"LC_ALL": "C"},
                                stdin=stdin, stdout=subprocess.DEVNULL, stderr=subprocess.PIPE,
                                timeout=120)
    if result.returncode:
        raise RuntimeError(f"{command[0].name} exited with {result.returncode}: {result.stderr!r}")
    return rss_bytes(result.stderr, system)


def require_outcome(name: str, implementation: str, result: subprocess.CompletedProcess,
                    status: int, output: bytes) -> None:
    if result.returncode != status or result.stdout != output or result.stderr:
        raise RuntimeError(
            f"{implementation} failed {name}: exit {result.returncode} (expected {status}), "
            f"stdout SHA-256 {hashlib.sha256(result.stdout).hexdigest()} "
            f"(expected {hashlib.sha256(output).hexdigest()}), stderr {result.stderr[:128]!r}"
        )


def verify_semantics(work: Path, commands: dict) -> dict:
    results = {}
    source = work / "stream-control.bin"
    for name, (payload, status, output) in UTF8_CONTROLS.items():
        source.write_bytes(payload)
        for implementation, command in commands.items():
            with source.open("rb") as stdin:
                result = subprocess.run(command, cwd=work, env={}, stdin=stdin,
                                        capture_output=True, timeout=10)
            require_outcome(name, implementation, result, status, output)
        results[name] = {
            "input_sha256": hashlib.sha256(payload).hexdigest(),
            "exit_status": status,
            "output_sha256": hashlib.sha256(output).hexdigest(),
        }

    for implementation, command in commands.items():
        with open(os.devnull, "wb") as unreadable:
            result = subprocess.run(command, cwd=work, env={}, stdin=unreadable,
                                    capture_output=True, timeout=10)
        require_outcome("unreadable-input", implementation, result, 74, b"")
        with open(os.devnull, "rb") as unwritable:
            result = subprocess.run(command, cwd=work, env={}, input=b"valid\r\n",
                                    stdout=unwritable, stderr=subprocess.PIPE, timeout=10)
        if result.returncode != 74 or result.stderr:
            raise RuntimeError(f"{implementation} failed unwritable-output: "
                               f"exit {result.returncode}, stderr {result.stderr[:128]!r}")
    results["unreadable-input"] = {"exit_status": 74}
    results["unwritable-output"] = {"exit_status": 74}
    return results


def compare(work: Path, commands: dict, runs: int, timer: Path, rss_runs: int = RSS_SAMPLES) -> dict:
    reports = {}
    source, capture = work / "input.bin", work / "output.bin"
    for name, sample in WORKLOADS.items():
        expected = fixture(source, sample)
        for command in commands.values():
            measure(command, work, source, capture)
            if digest(capture) != expected:
                raise RuntimeError(f"{command[0].name} produced incorrect bytes for {name}")
        samples = {key: [] for key in commands}
        for run in range(runs):
            for key in commands if run % 2 == 0 else reversed(commands):
                samples[key].append(measure(commands[key], work, source, Path(os.devnull)))
        medians = {key: statistics.median(values) for key, values in samples.items()}
        memory = {key: [] for key in commands}
        for run in range(rss_runs):
            for key in commands if run % 2 == 0 else reversed(commands):
                memory[key].append(measure_rss(timer, commands[key], work, source))
        peaks = {key: max(values) for key, values in memory.items()}
        reports[name] = {
            "input_bytes": source.stat().st_size, "input_sha256": digest(source),
            "output_sha256": expected, "times_ns": samples, "median_ns": medians,
            "oxid_over_rust": medians["oxid"] / medians["rust"],
            "rss_samples_bytes": memory, "peak_rss_bytes": peaks,
            "peak_rss_oxid_over_rust": peaks["oxid"] / peaks["rust"],
        }
    return reports


def record_confidence_intervals(report: dict) -> None:
    """Resample paired Oxid and Rust measurements from each benchmark round."""
    generator = random.Random(0)
    draws_by_workload = []

    def interval(samples):
        cuts = statistics.quantiles(samples, n=40, method="inclusive")
        return [cuts[0], cuts[-1]]

    for workload in report["workloads"].values():
        samples = workload["times_ns"]
        pairs = list(zip(samples["oxid"], samples["rust"], strict=True))
        draws = []
        for _ in range(BOOTSTRAP_DRAWS):
            oxid, rust = zip(*generator.choices(pairs, k=len(pairs)))
            draws.append(statistics.median(oxid) / statistics.median(rust))
        workload["oxid_over_rust_ci95"] = interval(draws)
        draws_by_workload.append(draws)
    report["geometric_mean_ratio_ci95"] = interval([
        statistics.geometric_mean(draw) for draw in zip(*draws_by_workload, strict=True)
    ])
    report["bootstrap_draws"] = BOOTSTRAP_DRAWS


def evaluate_budget(workloads: dict, rounds: int) -> dict:
    """Apply the elapsed time and memory budgets to the measured streaming inputs."""
    return evaluate_workloads(workloads, rounds, WORKLOADS, "UTF-8 streaming")


def evaluate_workloads(workloads: dict, rounds: int, expected: dict, scope: str) -> dict:
    """Evaluate exactly the named corpus, including every time and memory sample."""
    if type(rounds) is not int or rounds < MIN_BUDGET_SAMPLES:
        raise ValueError(f"need at least {MIN_BUDGET_SAMPLES} rounds")
    if not expected or set(workloads) != set(expected):
        raise ValueError(f"expected every fixed {scope} workload")
    violations = []
    product = Fraction(1)
    for name in expected:
        row = workloads[name]
        for metric in ("times_ns", "rss_samples_bytes"):
            samples = row[metric]
            if set(samples) != {"oxid", "rust"} or any(
                len(values) != rounds or any(type(n) is not int or n <= 0 for n in values)
                for values in samples.values()
            ):
                raise ValueError(f"invalid {metric} samples for {name}")
        times, memory = row["times_ns"], row["rss_samples_bytes"]
        # Compare the product to the powered limit. An exact tie at the
        # inclusive limit must survive rounding in the displayed geometric mean.
        ratio = Fraction(statistics.median(times["oxid"])) / Fraction(statistics.median(times["rust"]))
        peak = Fraction(max(memory["oxid"]), max(memory["rust"]))
        product *= ratio
        if ratio > WORKLOAD_TIME_LIMIT:
            violations.append(f"{name} median time")
        if peak > PEAK_RSS_LIMIT:
            violations.append(f"{name} peak RSS")
    if product > MEAN_TIME_LIMIT ** len(expected):
        violations.append("geometric mean time")
    return {
        "scope": scope + " on the measured host",
        "rounds_per_workload": rounds,
        "maximum_oxid_over_rust": {
            "geometric_mean_time": float(MEAN_TIME_LIMIT),
            "workload_median_time": float(WORKLOAD_TIME_LIMIT),
            "workload_peak_rss": float(PEAK_RSS_LIMIT),
        },
        "violations": violations,
        "passed": not violations,
    }


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--oxid", type=Path, required=True)
    parser.add_argument("--rustc", type=Path, default=Path(shutil.which("rustc") or "rustc"))
    parser.add_argument("--llvm-bin", type=Path, required=True)
    parser.add_argument("--time-bin", type=Path, default=Path("/usr/bin/time"),
                        help="GNU time on Linux or system time on macOS")
    parser.add_argument("--output", type=Path, required=True)
    parser.add_argument("--runs", type=int, default=MIN_BUDGET_SAMPLES)
    parser.add_argument("--check-budget", action="store_true",
                        help="measure time and peak RSS for every round and enforce the streaming budgets")
    args = parser.parse_args()
    if args.runs < 1:
        parser.error("--runs must be positive")
    if args.check_budget and args.runs < MIN_BUDGET_SAMPLES:
        parser.error(f"--check-budget requires at least {MIN_BUDGET_SAMPLES} runs")
    if args.output.exists():
        parser.error("--output already exists")
    try:
        env = dict(os.environ, OXID_LLVM_BIN=str(args.llvm_bin.resolve(strict=True)))
        timer = args.time_bin.resolve(strict=True)
        with tempfile.TemporaryDirectory(prefix="oxid-utf8-benchmark-") as directory:
            work = Path(directory)
            commands, report = prepare(work, args.oxid.resolve(strict=True), args.rustc.absolute(), env)
            report["stream_conformance"] = verify_semantics(work, commands)
            rss_runs = args.runs if args.check_budget else RSS_SAMPLES
            report["workloads"] = compare(work, commands, args.runs, timer, rss_runs)
            report["driver_sha256"] = digest(Path(__file__))
            report["python_version"] = platform.python_version()
            report["clock_resolution_seconds"] = time.get_clock_info("perf_counter").resolution
            if args.check_budget:
                report["budget"] = evaluate_budget(report["workloads"], args.runs)
            report["rss_timer"] = {"path": str(timer), "sha256": digest(timer),
                                   "samples_per_workload": rss_runs}
            report["geometric_mean_ratio"] = statistics.geometric_mean(
                workload["oxid_over_rust"] for workload in report["workloads"].values())
            record_confidence_intervals(report)
            if hasattr(os, "sched_getaffinity"):
                report["cpu_affinity"] = sorted(os.sched_getaffinity(0))
        with args.output.open("x", encoding="utf-8") as stream:
            json.dump(report, stream, indent=2)
            stream.write("\n")
    except (OSError, RuntimeError, ValueError, subprocess.TimeoutExpired) as error:
        parser.exit(1, f"UTF-8 benchmark failed: {error}\n")
    lower, upper = report["geometric_mean_ratio_ci95"]
    print(f"Oxid/Rust median ratio across workloads {report['geometric_mean_ratio']:.3f} "
          f"(95% confidence interval {lower:.3f} to {upper:.3f})")
    if args.check_budget:
        if not report["budget"]["passed"]:
            print("Exceeded " + ", ".join(report["budget"]["violations"]), file=sys.stderr)
            return 1
        print("UTF-8 streaming budgets passed")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
