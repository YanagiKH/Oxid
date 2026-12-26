#!/usr/bin/env python3
"""Measure verified HTTPS updates on a temporary, local instance of the counter."""
import argparse
from collections import Counter
from concurrent.futures import FIRST_EXCEPTION, ThreadPoolExecutor, wait
from datetime import datetime, timezone
import json
import math
from pathlib import Path
import platform
import sqlite3
import ssl
import tempfile
import threading
import time

from verify_counter_service import (
    digest, exchange, metrics, read_value, require, serving, test_identity, update,
)


def percentile(histogram, fraction):
    rank = math.ceil(sum(histogram.values()) * fraction)
    for milliseconds, count in sorted(histogram.items()):
        rank -= count
        if rank <= 0:
            return milliseconds
    raise ValueError("empty latency histogram")


def sample(process, port, context, start):
    row = {"elapsed_seconds": time.monotonic() - start, "metrics": metrics(port, context)}
    require(process.poll() is None, "server stopped during the workload")
    if platform.system() == "Linux":
        root = Path("/proc") / str(process.pid)
        fields = dict(line.split(":", 1) for line in (root / "status").read_text().splitlines())
        row.update(resident_kib=int(fields["VmRSS"].split()[0]), threads=int(fields["Threads"]),
                   file_descriptors=sum(1 for _ in (root / "fd").iterdir()))
    return row


def measure(port, context, duration, clients, readers, rate, interval, process):
    # Each successful PUT raises the value by exactly one. The response to a
    # conflict supplies the next precondition without an extra round trip.
    start = None

    def start_clock():
        nonlocal start
        start = time.monotonic()

    barrier = threading.Barrier(clients, action=start_clock, timeout=30)
    stop = threading.Event()

    def worker(reader):
        latency = Counter()
        accepted = conflicts = reads = current = 0
        barrier.wait()
        try:
            while not stop.is_set() and time.monotonic() - start < duration:
                began = time.monotonic_ns()
                if reader:
                    status, response = exchange(port, context=context)
                else:
                    status, response = update(port, current, current + 1, context)
                latency[(time.monotonic_ns() - began + 999999) // 1000000] += 1
                if status not in (200, 409):
                    method = "GET" if reader else "PUT"
                    stop.set()
                    raise ValueError(f"{method} after {time.monotonic() - start:.3f}s: "
                                     f"unexpected HTTP {status}: {response}")
                value = response["value"]
                require(type(value) is int, "invalid counter response")
                if reader:
                    require(status == 200 and value >= current, "read moved backwards")
                    reads += 1
                elif status == 200:
                    require(value == current + 1, "unexpected successful update")
                    accepted += 1
                else:
                    require(status == 409 and value > current, "invalid conflict response")
                    conflicts += 1
                current = value
                if rate:
                    delay = clients / rate - (time.monotonic_ns() - began) / 1e9
                    remaining = duration - (time.monotonic() - start)
                    if delay > 0 and remaining > 0:
                        stop.wait(min(remaining, delay))
        except BaseException:
            stop.set()
            raise
        return accepted, conflicts, reads, latency

    samples = []
    with ThreadPoolExecutor(max_workers=clients) as pool:
        results = [pool.submit(worker, i < readers) for i in range(clients)]
        try:
            while interval:
                done, pending = wait(results, timeout=interval, return_when=FIRST_EXCEPTION)
                if not pending or any(task.exception() for task in done):
                    break
                if start is not None:
                    row = sample(process, port, context, start)
                    samples.append(row)
                    print(json.dumps(row, sort_keys=True), flush=True)
            rows = [task.result() for task in results]
        finally:
            stop.set()
    elapsed = time.monotonic() - start
    successes = sum(row[0] for row in rows)
    conflicts = sum(row[1] for row in rows)
    reads = sum(row[2] for row in rows)
    require(elapsed >= duration and successes > 0, "workload did not finish")
    require(not readers or reads > 0, "no reads completed")
    requests = reads + successes + conflicts
    read_value(port, successes, context)
    reported = metrics(port, context, updates=successes, conflicts=conflicts, reads=reads + 2,
                       busy=0, timeouts=0, db_active=0)
    latencies = Counter()
    for _, _, _, bins in rows:
        latencies.update(bins)
    return {
        "server_metrics": reported, "samples": samples,
        "readers": readers, "reads": reads, "request_rate_limit": rate,
        "sample_interval_seconds": interval,
        "clients": clients, "requested_seconds": duration, "elapsed_seconds": elapsed,
        "updates": successes, "conflicts": conflicts, "requests": requests,
        "requests_per_second": requests / elapsed,
        "latency_upper_ms": {str(n): percentile(latencies, n / 100) for n in (50, 95, 99, 100)},
        "latency_histogram_upper_ms": dict(sorted(latencies.items())),
    }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("executable", type=Path)
    parser.add_argument("--seconds", type=int, default=60)
    parser.add_argument("--sqlite", action="store_true")
    parser.add_argument("--clients", type=int, default=8, choices=range(1, 9))
    parser.add_argument("--readers", type=int, default=0,
                        help="number of clients that only read, leaving at least one writer")
    parser.add_argument("--rate", type=int, default=0,
                        help="target requests per second across clients, zero for no limit")
    parser.add_argument("--sample-seconds", type=int, default=0,
                        help="print periodic service and process statistics, zero to disable")
    parser.add_argument("--output", type=Path, required=True)
    args = parser.parse_args()
    if args.seconds < 1:
        parser.error("--seconds must be positive")
    if not 0 <= args.readers < args.clients:
        parser.error("--readers must leave at least one writer")
    if args.rate < 0 or args.sample_seconds < 0:
        parser.error("--rate and --sample-seconds cannot be negative")
    if args.output.exists():
        parser.error("choose a new output file")
    binary = args.executable.resolve(strict=True)
    report = {"host": platform.platform(), "binary_sha256": digest(binary),
              "started": datetime.now(timezone.utc).isoformat(), "client_tls": ssl.OPENSSL_VERSION,
              "storage": "sqlite" if args.sqlite else "file"}
    # Allow startup and restart even when the requested duration spans full days.
    days = args.seconds // 86400 + 2
    with tempfile.TemporaryDirectory() as directory, test_identity(days) as (identity, cert, _):
        context = ssl.create_default_context(cafile=str(cert))
        options = {"identity": identity, "context": context, "sqlite": args.sqlite}
        processes = []
        with serving([binary], Path(directory), {}, 0, processes=processes, **options) as port:
            report.update(measure(port, context, args.seconds, args.clients, args.readers, args.rate,
                                  args.sample_seconds, processes[0]))
        with serving([binary], Path(directory), {}, report["updates"], **options) as port:
            metrics(port, context, updates=0, conflicts=0, busy=0, timeouts=0, reads=1)
            report["verified_after_restart"] = report["updates"]
        if args.sqlite:
            path = Path(directory).resolve() / "counter.sqlite3"
            database = sqlite3.connect(path.as_uri() + "?mode=ro", uri=True, timeout=2)
            try:
                require(database.execute("PRAGMA integrity_check").fetchall() == [("ok",)],
                        "SQLite integrity check failed")
                rows = database.execute("SELECT id, value FROM counter").fetchall()
                require(rows == [(1, report["updates"])], "unexpected persisted counter")
                report["sqlite"] = {"integrity": "ok", "rows": len(rows), "value": rows[0][1],
                                    "file_bytes": path.stat().st_size, "sha256": digest(path)}
            finally:
                database.close()
    require(digest(binary) == report["binary_sha256"], "executable changed during the run")
    report["finished"] = datetime.now(timezone.utc).isoformat()
    with args.output.open("x", encoding="utf-8") as out:
        json.dump(report, out, indent=2)
        out.write("\n")
    print(f"{report['requests']} HTTPS requests, {report['updates']} saved updates, restart verified")


if __name__ == "__main__":
    main()
