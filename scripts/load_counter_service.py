#!/usr/bin/env python3
"""Measure verified HTTPS updates on a temporary, local instance of the counter."""
import argparse
from collections import Counter
from concurrent.futures import ThreadPoolExecutor
from datetime import datetime, timezone
import json
import math
from pathlib import Path
import platform
import ssl
import tempfile
import threading
import time

from verify_counter_service import digest, metrics, read_value, require, serving, test_identity, update


def percentile(histogram, fraction):
    rank = math.ceil(sum(histogram.values()) * fraction)
    for milliseconds, count in sorted(histogram.items()):
        rank -= count
        if rank <= 0:
            return milliseconds
    raise ValueError("empty latency histogram")


def measure(port, context, duration, clients):
    # Each successful PUT raises the value by exactly one. The response to a
    # conflict supplies the next precondition without an extra round trip.
    start = None

    def start_clock():
        nonlocal start
        start = time.monotonic()

    barrier = threading.Barrier(clients, action=start_clock, timeout=30)
    stop = threading.Event()

    def worker():
        latency = Counter()
        accepted = conflicts = current = 0
        barrier.wait()
        try:
            while not stop.is_set() and time.monotonic() - start < duration:
                began = time.monotonic_ns()
                status, response = update(port, current, current + 1, context)
                latency[(time.monotonic_ns() - began + 999999) // 1000000] += 1
                value = response["value"]
                require(type(value) is int, "invalid counter response")
                if status == 200:
                    require(value == current + 1, "unexpected successful update")
                    accepted += 1
                else:
                    require(status == 409 and value > current, "invalid conflict response")
                    conflicts += 1
                current = value
        except BaseException:
            stop.set()
            raise
        return accepted, conflicts, latency

    with ThreadPoolExecutor(max_workers=clients) as pool:
        results = [pool.submit(worker) for _ in range(clients)]
        rows = [task.result() for task in results]
    elapsed = time.monotonic() - start
    successes = sum(row[0] for row in rows)
    conflicts = sum(row[1] for row in rows)
    require(elapsed >= duration and successes > 0, "workload did not finish")
    read_value(port, successes, context)
    reported = metrics(port, context, updates=successes, conflicts=conflicts, reads=2, busy=0, timeouts=0)
    latencies = Counter()
    for _, _, bins in rows:
        latencies.update(bins)
    return {
        "server_metrics": reported,
        "clients": clients, "requested_seconds": duration, "elapsed_seconds": elapsed,
        "updates": successes, "conflicts": conflicts, "requests": successes + conflicts,
        "requests_per_second": (successes + conflicts) / elapsed,
        "latency_upper_ms": {str(n): percentile(latencies, n / 100) for n in (50, 95, 99, 100)},
        "latency_histogram_upper_ms": dict(sorted(latencies.items())),
    }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("executable", type=Path)
    parser.add_argument("--seconds", type=int, default=60)
    parser.add_argument("--sqlite", action="store_true")
    parser.add_argument("--clients", type=int, default=8, choices=range(1, 9))
    parser.add_argument("--output", type=Path, required=True)
    args = parser.parse_args()
    if args.seconds < 1:
        parser.error("--seconds must be positive")
    if args.output.exists():
        parser.error("choose a new output file")
    binary = args.executable.resolve(strict=True)
    report = {"host": platform.platform(), "binary_sha256": digest(binary),
              "started": datetime.now(timezone.utc).isoformat(), "client_tls": ssl.OPENSSL_VERSION,
              "storage": "sqlite" if args.sqlite else "file"}
    with tempfile.TemporaryDirectory() as directory, test_identity() as (identity, cert, _):
        context = ssl.create_default_context(cafile=str(cert))
        options = {"identity": identity, "context": context, "sqlite": args.sqlite}
        with serving([binary], Path(directory), {}, 0, **options) as port:
            report.update(measure(port, context, args.seconds, args.clients))
        with serving([binary], Path(directory), {}, report["updates"], **options) as port:
            metrics(port, context, updates=0, conflicts=0, busy=0, timeouts=0, reads=1)
            report["verified_after_restart"] = report["updates"]
    require(digest(binary) == report["binary_sha256"], "executable changed during the run")
    report["finished"] = datetime.now(timezone.utc).isoformat()
    with args.output.open("x", encoding="utf-8") as out:
        json.dump(report, out, indent=2)
        out.write("\n")
    print(f"{report['requests']} HTTPS requests, {report['updates']} saved updates, restart verified")


if __name__ == "__main__":
    main()
