#!/usr/bin/env python3
"""Build the HTTPS counter, exercise failures and measure the same binary under load."""
import argparse
from datetime import datetime
import json
import math
from pathlib import Path
import platform
import re
import subprocess
import sys
import time

import verify_counter_service as service
from verify_counter_service import digest, require

DURATION = 48 * 60 * 60
SAMPLE_DURATION = 12
CLIENTS, READERS, RATE = 8, 3, 120
FAILURE_CASES = {
    "oversized-body-orderly-close", "eight-slots-and-backlog", "timeout", "sigterm-with-partial-put", "restart-after-kill",
    "short-write-recovery", "tls-incomplete-handshake", "tls-untrusted-certificate",
    "https-eight-simultaneous-updates", "sqlite-busy-writer", "sqlite-commit-rollback",
    "sqlite-two-process-writers", "sqlite-integrity", "sqlite-reuse-after-exhaustion",
    "sqlite-kill-during-update", "sqlite-restart-after-interruption", "sqlite-short-reader-lock",
}
COUNTERS = ("reads", "updates", "conflicts", "peak", "db_peak", "db_waits")
GAUGES = ("active", "db_active", "busy", "timeouts")


def integer(value, minimum=0):
    return type(value) is int and value >= minimum


def seconds(value):
    return type(value) in (int, float) and math.isfinite(value) and value > 0


def verify_build(directory, compiler):
    report = json.loads((directory / "result.json").read_bytes())
    require(report["compiler_sha256"] == digest(compiler), "compiler changed")
    require(report["archive_sha256"] == digest(directory / "counter-service.oxpkg.tar"),
            "package changed")
    for profile in ("dev", "release"):
        result = report[profile]
        require(result["binary_sha256"] == digest(directory / profile / "counter-service"),
                f"{profile} binary changed")
        cases = result["cases"]
        missing = FAILURE_CASES.difference(cases)
        require(not missing and len(cases) == len(set(cases)), f"{profile} failure coverage: {missing}")
    return report


def verify_metrics(current, previous):
    require(all(integer(current[k]) for k in COUNTERS + GAUGES), "invalid metric")
    require(current["busy"] == current["timeouts"] == 0, "busy or timed-out requests")
    require(1 <= current["active"] <= current["peak"] <= CLIENTS, "invalid client occupancy")
    require(0 <= current["db_active"] <= current["db_peak"] <= 4, "invalid pool occupancy")
    require(all(current[k] >= previous.get(k, 0) for k in COUNTERS), "server counters went backwards")


def verify_samples(rows, interval, elapsed, final):
    require(isinstance(rows, list) and rows, "no resource samples")
    last = 0
    previous = {}
    for row in rows:
        moment = row["elapsed_seconds"]
        require(seconds(moment) and last < moment <= elapsed, "invalid sample time")
        # Sampling waits one interval and performs one HTTPS exchange (10s timeout).
        require(moment - last <= interval + 10, "missing server observations")
        for key in ("resident_kib", "file_descriptors", "threads"):
            require(integer(row[key], 1), f"invalid {key}")
        current = row["metrics"]
        verify_metrics(current, previous)
        require(current["reads"] > previous.get("reads", 0)
                and current["updates"] > previous.get("updates", 0), "traffic stalled")
        previous, last = current, moment
    require(elapsed - last <= interval + 10, "missing final observations")
    verify_metrics(final, previous)
    return {k: max(row[k] for row in rows)
            for k in ("resident_kib", "file_descriptors", "threads")}


def verify_latency(report):
    histogram = report["latency_histogram_upper_ms"]
    require(isinstance(histogram, dict) and histogram, "no latency histogram")
    bins = []
    for key, count in histogram.items():
        require(re.fullmatch("[1-9][0-9]*", key) and integer(count, 1), "invalid latency bin")
        bins.append((int(key), count))
    total = report["requests"]
    require(sum(n for _, n in bins) == total, "incomplete latency histogram")
    for pct in (50, 95, 99, 100):
        rank = (total * pct + 99) // 100
        for limit, count in sorted(bins):
            rank -= count
            if rank <= 0:
                observed = report["latency_upper_ms"][str(pct)]
                require(integer(observed) and observed == limit, f"incorrect p{pct}")
                break


def verify_load(report, binary_sha256, *, sample):
    duration, interval = (SAMPLE_DURATION, 2) if sample else (DURATION, 300)
    require(report["binary_sha256"] == binary_sha256, "workload used a different binary")
    require(report["storage"] == "sqlite" and report["client_tls"].startswith("OpenSSL "),
            "expected HTTPS with SQLite")
    for key, expected in {"requested_seconds": duration, "sample_interval_seconds": interval,
                          "clients": CLIENTS, "readers": READERS, "request_rate_limit": RATE}.items():
        require(integer(report[key]) and report[key] == expected, f"wrong {key}")
    start, finish = (datetime.fromisoformat(report[k]) for k in ("started", "finished"))
    require(start.tzinfo and finish.tzinfo and start < finish, "invalid wall clock interval")
    elapsed = report["elapsed_seconds"]
    require(seconds(elapsed) and elapsed >= duration, "incomplete load trial")
    require(all(integer(report[k], 1) for k in ("updates", "conflicts", "reads", "requests")),
            "incomplete mixed traffic")
    updates = report["updates"]
    require(report["requests"] == updates + report["reads"] + report["conflicts"],
            "inconsistent request count")
    require(math.isclose(report["requests_per_second"], report["requests"] / elapsed),
            "incorrect request rate")
    verify_latency(report)
    metrics = report["server_metrics"]
    peaks = verify_samples(report["samples"], interval, elapsed, metrics)
    # Health checks read once before and once after the timed requests.
    require(metrics["reads"] == report["reads"] + 2 and metrics["updates"] == updates
            and metrics["conflicts"] == report["conflicts"], "server and clients disagree")
    require(metrics["db_active"] == 0 and metrics["db_peak"] >= 2 and metrics["peak"] >= 2,
            "no concurrent pool use or unfinished database work")
    db = report["sqlite"]
    require(integer(report["verified_after_restart"]) and report["verified_after_restart"] == updates
            and db["integrity"] == "ok" and integer(db["rows"]) and db["rows"] == 1
            and integer(db["value"]) and db["value"] == updates and integer(db["file_bytes"], 1)
            and re.fullmatch("[0-9a-f]{64}", db["sha256"]), "failed SQLite recovery")
    return peaks


def collect(compiler, llvm, output, *, sample):
    require(platform.system() == "Linux", "Linux process telemetry required")
    original = digest(compiler)
    service.verify(compiler, llvm, output)
    built = verify_build(output, compiler)
    require(original == built["compiler_sha256"], "compiler changed while building")
    duration, interval = (SAMPLE_DURATION, 2) if sample else (DURATION, 300)
    script = Path(__file__).with_name("load_counter_service.py")
    binary = output / "release/counter-service"
    raw = output / "load.json"
    start = time.monotonic()
    subprocess.run([sys.executable, "-B", script, binary, "--sqlite", "--clients", str(CLIENTS),
                    "--readers", str(READERS), "--rate", str(RATE), "--seconds", str(duration),
                    "--sample-seconds", str(interval), "--output", raw],
                   check=True, timeout=duration + 180)
    elapsed = time.monotonic() - start
    require(verify_build(output, compiler) == built, "build evidence changed during load")
    report = json.loads(raw.read_bytes())
    peaks = verify_load(report, built["release"]["binary_sha256"], sample=sample)
    require(duration <= report["elapsed_seconds"] <= elapsed, "load clock mismatch")
    summary = {
        "workload": "HTTPS and SQLite", "mode": "sample" if sample else "48-hour",
        "completed_48_hours": not sample and elapsed >= DURATION,
        "host": report["host"], "compiler_sha256": original, "binary_sha256": digest(binary),
        "archive_sha256": built["archive_sha256"], "build_report_sha256": digest(output / "result.json"),
        "load_report_sha256": digest(raw), "load_script_sha256": digest(script),
        "requests": report["requests"], "updates": report["updates"],
        "elapsed_seconds": report["elapsed_seconds"], "sampled_maxima": peaks,
    }
    with (output / "endurance.json").open("x", encoding="utf-8") as stream:
        json.dump(summary, stream, indent=2)
        stream.write("\n")
    print(f"Verified {summary['mode']} run of {report['requests']} requests and SQLite recovery")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("compiler", type=Path)
    parser.add_argument("--llvm-bin", type=Path, required=True)
    parser.add_argument("--output", type=Path, required=True)
    parser.add_argument("--sample", action="store_true",
                        help="run a 12-second CI sample, which cannot count as a 48-hour run")
    args = parser.parse_args()
    collect(args.compiler.resolve(strict=True), args.llvm_bin.resolve(strict=True),
            args.output.resolve(), sample=args.sample)
