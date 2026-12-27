#!/usr/bin/env python3
"""Compare the parcel library and a Rust implementation with identical callers."""
from __future__ import annotations

import argparse
from collections.abc import Iterator
import hashlib
import itertools
import json
import os
from pathlib import Path
import platform
import shutil
import statistics
import struct
import subprocess
import tempfile

from benchmark_utf8_application import (
    MIN_BUDGET_SAMPLES, RSS_SAMPLES, checked, digest, evaluate_workloads, measure,
    measure_rss, record_confidence_intervals,
)

APP = Path(__file__).resolve().parents[1] / "apps/parcel-rates"
DRIVERS = {"text": "clients/quote.rs", "batch": "benchmark/batches.rs"}
WORKLOADS = {"text": "text", "batch": "batch", "mixed": "batch"}
RATES = ((350, 65), (550, 100), (750, 135))
LIMITS = (
    (-2147483648, 1, 0), (2147483647, 1, 0), (0, 0, 3), (30001, 3, 0),
    (500, 0, 0), (500, 4, -1), (501, 1, -1), (501, 3, 2),
    (1, 1, 0), (500, 1, 1), (501, 1, 1), (1000, 3, 0), (30000, 3, 1),
)
PASSES = 32


def price(grams: int, zone: int, express: int) -> int:
    """Use the published zone table and count half-kilograms rounded up."""
    if not 1 <= grams <= 30000:
        return -1
    if not 1 <= zone <= 3:
        return -2
    if express not in (0, 1):
        return -3
    initial, extra = RATES[zone - 1]
    total = initial + ((grams + 499) // 500 - 1) * extra
    return total + (total + 1) // 2 if express else total


def rows(name: str) -> Iterator[tuple[int, int, int]]:
    if name not in WORKLOADS:
        raise ValueError("unknown parcel workload")
    valid = itertools.product(range(1, 30001), range(1, 4), (0, 1))
    for i, row in enumerate(valid):
        yield row
        if name == "mixed":
            yield LIMITS[i % len(LIMITS)]
    yield from LIMITS


def fixture(name: str, path: Path) -> dict:
    expected = hashlib.sha256()
    count = 0
    with path.open("xb") as stream:
        for row in rows(name):
            answer = price(*row)
            if WORKLOADS[name] == "text":
                stream.write(("%d %d %d\n" % row).encode("ascii"))
                expected.update(f"{answer}\n".encode("ascii"))
            else:
                stream.write(struct.pack("<iii", *row))
                expected.update(struct.pack("<i", answer))
            count += 1
    return {
        "rows": count, "passes": 1 if name == "text" else PASSES,
        "input_bytes": path.stat().st_size, "input_sha256": digest(path),
        "output_sha256": expected.hexdigest(),
    }


def prepare(work: Path, oxid: Path, rustc: Path, llvm: Path) -> tuple[dict, dict]:
    project = work / "parcel-rates"
    shutil.copytree(APP, project, ignore=shutil.ignore_patterns(".oxid", "dist", "__pycache__"))
    env = dict(os.environ, OXID_CACHE_DIR=str(work / "cache"), OXID_LLVM_BIN=str(llvm))
    env.pop("OXID_PATH", None)
    checked([oxid, "test", "--frozen"], project, env)
    library = work / "lib"
    checked([oxid, "library", "--frozen", "--profile=release", "--rust", "--batch",
             "--export", "crate::quote", "--output", library], project, env)
    metadata = json.loads((library / "metadata.json").read_bytes())
    binary = library / "liboxid_library.so"
    bindings = library / "oxid_library.rs"
    if (metadata.get("schema") != "oxid-scalar-native-library-v1"
            or metadata.get("abi_version") != 1
            or metadata.get("compiler_sha256") != digest(oxid)
            or metadata.get("header_sha256") != digest(library / "oxid_library.h")
            or metadata.get("execution_policy") != "bounded"
            or metadata.get("fuel") != 1_000_000
            or metadata.get("parameters") != ["i32"] * 3
            or metadata.get("result") != "i32"
            or metadata.get("sources") != [{"package": 0, "path": "src/lib.ox",
                                            "sha256": digest(project / "src/lib.ox")}]
            or metadata.get("library_sha256") != digest(binary)
            or metadata.get("rust_sha256") != digest(bindings)
            or metadata.get("profile") != "release"
            or metadata.get("symbol") != "oxid_library_batch_v1"
            or metadata.get("export") != "crate::quote"):
        raise ValueError("unexpected parcel library")
    sources = [*DRIVERS.values(), "benchmark/reference.rs", "src/lib.ox", "oxid.toml", "oxid.lock"]
    if f"const PASSES: usize = {PASSES};" not in (project / DRIVERS["batch"]).read_text():
        raise ValueError("batch pass count changed")
    options = ["--edition=2021", "-C", "opt-level=2", "-C", "overflow-checks=yes"]
    info = {
        "oxid": checked([oxid, "--version"], work, env),
        "llvm": checked([llvm / "llc", "--version"], work, env).splitlines()[0],
        "rustc": checked([rustc, "-vV"], work, env),
        "rust_flags": options, "library": metadata,
        "inputs": {name: digest(project / name) for name in sources}, "binaries": {},
    }
    commands = {}
    for driver, filename in DRIVERS.items():
        commands[driver] = {}
        for language, source in (("oxid", bindings), ("rust", project / "benchmark/reference.rs")):
            executable = library / f"{driver}-{language}"
            command = [rustc, *options, project / filename, "-o", executable]
            if language == "oxid":
                command.extend(["-L", f"native={library}", "-C", "link-arg=-Wl,-rpath,$ORIGIN"])
            checked(command, work, dict(env, OXID_BINDINGS=str(source)))
            commands[driver][language] = [executable]
            info["binaries"][executable.name] = digest(executable)
    return commands, info


def check_errors(work: Path, commands: dict) -> int:
    bad = [b"1 2", b"200 1 0 1", b"1 1 3.5", b"1 0 2147483648", b"-2147483649 3 0",
           b"1 1 1" + b" " * 124, b"\xff 2 1", b"\x00 2 1", b"\n"]
    cases = [(b"", 0, b"", b""), (b"+501\t1 1\r\n1000 3 0", 0, b"623\n885\n", b"")]
    cases += [(b"501 1 1\n" + line, 2, b"", b"Invalid input on line 2\n") for line in bad]
    cases.append((b"1 1 0\n" * 129 + b"bad", 2, b"350\n" * 128, b"Invalid input on line 130\n"))
    for source, code, stdout, stderr in cases:
        for language, command in commands["text"].items():
            result = subprocess.run(command, cwd=work, env={}, input=source,
                                    capture_output=True, timeout=30)
            if (result.returncode, result.stdout, result.stderr) != (code, stdout, stderr):
                raise RuntimeError(f"incorrect {language} response to {source[:30]!r}")
    return len(cases)


def compare(work: Path, commands: dict, runs: int, timer: Path, rss_runs: int) -> dict:
    results = {}
    for name, driver in WORKLOADS.items():
        source = work / f"{name}.in"
        row = results[name] = fixture(name, source)
        for language, command in commands[driver].items():
            capture = work / f"{name}-{language}.out"
            measure(command, work, source, capture)
            if digest(capture) != row["output_sha256"]:
                raise RuntimeError(f"{language} price mismatch for {name}")
    # Time only after every implementation and workload passed the byte oracle.
    for name, driver in WORKLOADS.items():
        source = work / f"{name}.in"
        row = results[name]
        programs = commands[driver]
        samples = {key: [] for key in programs}
        rss = {key: [] for key in programs}
        for i in range(runs):
            for key in programs if i % 2 == 0 else reversed(programs):
                samples[key].append(measure(programs[key], work, source, Path(os.devnull)))
        for i in range(rss_runs):
            for key in programs if i % 2 == 0 else reversed(programs):
                rss[key].append(measure_rss(timer, programs[key], work, source))
        medians = {key: statistics.median(values) for key, values in samples.items()}
        peaks = {key: max(values) for key, values in rss.items()}
        row.update(times_ns=samples, median_ns=medians,
                   oxid_over_rust=medians["oxid"] / medians["rust"],
                   rss_samples_bytes=rss, peak_rss_bytes=peaks,
                   peak_rss_oxid_over_rust=peaks["oxid"] / peaks["rust"])
        if digest(source) != row["input_sha256"]:
            raise ValueError("input changed during measurement")
        print(f'{name} Oxid/Rust {row["oxid_over_rust"]:.3f}', flush=True)
    return results


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("oxid", type=Path)
    parser.add_argument("--rustc", default="rustc")
    parser.add_argument("--llvm-bin", type=Path, default=os.environ.get("OXID_LLVM_BIN"))
    parser.add_argument("--time-bin", type=Path, default=Path("/usr/bin/time"))
    parser.add_argument("--runs", type=int, default=MIN_BUDGET_SAMPLES)
    parser.add_argument("--check-budget", action="store_true")
    parser.add_argument("--output", type=Path, required=True)
    args = parser.parse_args()
    if platform.system() != "Linux":
        parser.error("the parcel benchmark requires Linux")
    if args.runs < 1 or (args.check_budget and args.runs < MIN_BUDGET_SAMPLES):
        parser.error("use a positive run count and at least 30 rounds to check budgets")
    if not args.llvm_bin:
        parser.error("set --llvm-bin or OXID_LLVM_BIN")
    if args.output.exists():
        parser.error("choose a new output file")
    rustc = shutil.which(args.rustc)
    if not rustc:
        parser.error("rustc is required")
    try:
        timer = args.time_bin.resolve(strict=True)
        with tempfile.TemporaryDirectory(prefix="oxid-parcels-") as temp:
            work = Path(temp)
            commands, info = prepare(work, args.oxid.resolve(strict=True), Path(rustc).absolute(),
                                     args.llvm_bin.resolve(strict=True))
            report = {
                "schema": 1, "platform": platform.platform(), "machine": platform.machine(),
                "cpu_count": os.cpu_count(), "cpu_affinity": sorted(os.sched_getaffinity(0)),
                "driver_sha256": digest(Path(__file__)),
                "measurement_sha256": digest(Path(__file__).with_name("benchmark_utf8_application.py")),
                "timer_sha256": digest(timer), "python_version": platform.python_version(),
                "tools": info, "runs": args.runs, "text_checks": check_errors(work, commands),
                "workloads": compare(work, commands, args.runs, timer,
                                     args.runs if args.check_budget else RSS_SAMPLES),
            }
        report["geometric_mean_ratio"] = statistics.geometric_mean(
            row["oxid_over_rust"] for row in report["workloads"].values())
        record_confidence_intervals(report)
        if args.check_budget:
            report["budget"] = evaluate_workloads(
                report["workloads"], args.runs, WORKLOADS, "parcel rates")
        with args.output.open("x", encoding="utf-8") as stream:
            json.dump(report, stream, indent=2)
            stream.write("\n")
    except (OSError, RuntimeError, ValueError, subprocess.TimeoutExpired) as error:
        parser.exit(1, f"parcel benchmark failed: {error}\n")
    low, high = report["geometric_mean_ratio_ci95"]
    print(f'Geometric mean {report["geometric_mean_ratio"]:.3f} (95% interval {low:.3f} to {high:.3f})')
    if args.check_budget and not report["budget"]["passed"]:
        print("Over budget for " + ", ".join(report["budget"]["violations"]))
        return 1
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
