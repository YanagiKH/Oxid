#!/usr/bin/env python3
"""Exercise local HTTP requests, durable updates and shutdown in Oxid and native builds."""
import argparse
from concurrent.futures import ThreadPoolExecutor
from contextlib import contextmanager, ExitStack
import hashlib
import http.client
import json
import os
from pathlib import Path
import platform
import resource
import shutil
import signal
import socket
import subprocess
import threading
import time

import linux_native_target
from verify_macos_native import macho

ROOT = Path(__file__).resolve().parents[1]
PROJECT = Path("apps/counter-service")
HOST = "127.0.0.1"
TEST_REPORT = b'test "requests": ok (exit status: 0)\ntests: 1 passed; 0 failed\n'


def require(ok, message):
    if not ok:
        raise ValueError(message)


def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def run(argv, cwd, env, status=0, stderr=b""):
    result = subprocess.run(argv, cwd=cwd, env=env, input=b"", capture_output=True, timeout=120)
    require(result.returncode == status and result.stderr == stderr,
            f"{argv} exited {result.returncode}, stderr {result.stderr[:512]!r}")
    if status:
        require(not result.stdout, f"unexpected stdout from {argv}")


def free_port():
    with socket.socket() as sock:
        sock.bind((HOST, 0))
        return sock.getsockname()[1]


def response(reply):
    require(reply.version == 11 and reply.getheader("Connection") == "close"
            and reply.getheader("Cache-Control") == "no-store"
            and reply.getheader("Content-Type") == "application/json", "incorrect HTTP response headers")
    data = reply.read()
    require(data.endswith(b"\n"), "incomplete JSON response")
    return reply.status, json.loads(data)


def exchange(port, body=None, path="/counter"):
    conn = http.client.HTTPConnection(HOST, port, timeout=10)
    try:
        if body is None:
            conn.request("GET", path)
        else:
            conn.request("PUT", path, json.dumps(body), {"Content-Type": "application/json"})
        return response(conn.getresponse())
    finally:
        conn.close()


def update(port, expected, value):
    return exchange(port, {"expected": expected, "value": value})


def read_value(port, expected):
    result = exchange(port)
    require(result == (200, {"value": expected}), f"expected {expected}, got {result}")


def short_write():
    # Permit the initial record and only 21 bytes of the following one.
    signal.signal(signal.SIGXFSZ, signal.SIG_IGN)
    _, hard = resource.getrlimit(resource.RLIMIT_FSIZE)
    resource.setrlimit(resource.RLIMIT_FSIZE, (61, hard))


@contextmanager
def serving(command, cwd, env, initial, signum=signal.SIGTERM, limit=False):
    port = free_port()
    with subprocess.Popen([*command, str(port)], cwd=cwd, env=env, stdin=subprocess.DEVNULL,
                          preexec_fn=short_write if limit else None,
                          stdout=subprocess.PIPE, stderr=subprocess.PIPE) as child:
        try:
            deadline = time.monotonic() + 30
            while True:
                if child.poll() is not None:
                    raise ValueError(f"service failed at startup ({child.returncode}): {child.stderr.read()!r}")
                try:
                    read_value(port, initial)
                    break
                except ConnectionRefusedError:
                    require(time.monotonic() < deadline, "server did not start")
                    time.sleep(.025)
            yield port
            if not limit:
                child.send_signal(signum)
            out, err = child.communicate(timeout=3)
            status = 74 if limit else (-signal.SIGKILL if signum == signal.SIGKILL else 0)
            message = b"Service stopped. Check counter.db and available resources.\n" if limit else b""
            require(child.returncode == status and not out and err == message,
                    f"shutdown failed ({child.returncode}): {out!r} {err!r}")
        finally:
            if child.poll() is None:
                child.kill()
                child.wait()


def race(port, current):
    gate = threading.Barrier(8, timeout=10)

    def submit(value):
        gate.wait()
        return value, update(port, current, value)

    with ThreadPoolExecutor(max_workers=8) as pool:
        results = list(pool.map(submit, range(101, 109)))
    winners = [value for value, (code, _) in results if code == 200]
    require(len(winners) == 1, f"expected one successful writer: {results}")
    winner = winners[0]
    for proposed, result in results:
        require(result == (200 if proposed == winner else 409, {"value": winner}),
                f"incorrect concurrent update response: {results}")
    read_value(port, winner)
    return winner


def connections(port, value):
    with ExitStack() as stack:
        def connect():
            return stack.enter_context(socket.create_connection((HOST, port), timeout=10))

        pending = [connect() for _ in range(8)]
        for client in pending:
            client.sendall(b"GET /counter HTTP/1.1\r\n")
        waiting = connect()
        waiting.sendall(b"GET /counter HTTP/1.1\r\nHost: localhost\r\n\r\n")
        waiting.settimeout(.2)
        try:
            waiting.recv(1, socket.MSG_PEEK)
        except socket.timeout:
            pass
        else:
            raise ValueError("a ninth request bypassed eight active connections")
        pending.pop().close()
        waiting.settimeout(10)
        reply = http.client.HTTPResponse(waiting)
        reply.begin()
        require(response(reply) == (200, {"value": value}), "server did not reuse a free slot")
        for client in pending:
            client.sendall(b"Host: localhost\r\n\r\n")
            reply = http.client.HTTPResponse(client)
            reply.begin()
            require(response(reply) == (200, {"value": value}), "partial GET failed")
    with socket.create_connection((HOST, port), timeout=10) as silent:
        start = time.monotonic()
        silent.sendall(b"GET ")
        read_value(port, value)
        require(silent.recv(1) == b"" and time.monotonic() - start >= 4.8, "invalid request timeout")
    read_value(port, value)


def exercise(command, cwd, env, native):
    cases = []
    db = cwd / "counter.db"
    for args in (["0"], ["65536"], ["abc"], ["1", "2"]):
        run([*command, *args], cwd, env, 64, b"Usage: counter-service [PORT]\n")
    require(not db.exists(), "invalid arguments created a database")
    cases.append("invalid-ports")
    with ExitStack() as shutdown:
        with serving(command, cwd, env, 0) as port:
            run([*command, str(free_port())], cwd, env, 73,
                b"Cannot open counter.db. Check permissions and stop other instances.\n")
            require(exchange(port, path="/missing") == (404, {"error": True}), "missing route")
            require(exchange(port, {"value": 7}) == (400, {"error": True}), "missing precondition")
            require(update(port, 0, -1) == (400, {"error": True}), "negative counter")
            require(exchange(port, {"value": "x" * 513}) == (413, {"error": True}), "oversized body")
            read_value(port, 0)
            require(update(port, 0, 37) == (200, {"value": 37}), "first update failed")
            require(update(port, 0, 99) == (409, {"value": 37}), "stale update overwrote counter")
            require(db.stat().st_size == 80, "wrong database size")
            version_two = db.read_bytes()
            cases += ["locked-database", "missing-route", "invalid-input", "update", "conflict"]
            winner = race(port, 37)
            cases.append("eight-simultaneous-updates")
            if native:
                connections(port, winner)
                cases += ["eight-slots-and-backlog", "fragmented-requests", "timeout"]
            idle = shutdown.enter_context(socket.create_connection((HOST, port), timeout=10))
            idle.sendall(b"PUT /counter HTTP/1.1\r\nHost: localhost\r\nContent-Length: 28\r\n\r\n{")
            read_value(port, winner)
    cases.append("sigterm-with-partial-put")
    with serving(command, cwd, env, winner, signal.SIGINT) as port:
        require(update(port, winner, 2147483647) == (200, {"value": 2147483647}), "max value")
    cases += ["restart", "sigint"]
    latest = db.read_bytes()
    require(len(latest) == 80 and latest[:40] != version_two[:40], "inactive slot was not updated")
    db.write_bytes(latest[:61])
    with serving(command, cwd, env, winner):
        pass
    db.write_bytes(latest[:-1] + b"?")
    with serving(command, cwd, env, winner) as port:
        require(update(port, winner, 77) == (200, {"value": 77}), "recovery write failed")
    with serving(command, cwd, env, 77):
        pass
    cases += ["truncated-slot", "corrupt-slot", "restart-after-repair"]
    with socket.socket() as reserved:
        reserved.bind((HOST, 0))
        reserved.listen()
        run([*command, str(reserved.getsockname()[1])], cwd, env, 69,
            b"Cannot listen on this port. Try a different port.\n")
    cases.append("port-in-use")
    for broken in (b"partial", b"?" * 80, latest + b"!"):
        db.write_bytes(broken)
        run([*command, str(free_port())], cwd, env, 74,
            b"Service stopped. Check counter.db and available resources.\n")
        require(db.read_bytes() == broken, "unreadable database was modified")
    db.unlink()
    cases.append("invalid-database")
    if native:
        with serving(command, cwd, env, 0, limit=True) as port:
            try:
                update(port, 0, 12345)
            except http.client.RemoteDisconnected:
                pass
            else:
                raise ValueError("incomplete write received an HTTP response")
        require(db.stat().st_size == 61, "short write was not exercised")
        with serving(command, cwd, env, 0, signal.SIGKILL) as port:
            require(update(port, 0, 39) == (200, {"value": 39}), "update after short write failed")
        with serving(command, cwd, env, 39):
            pass
        cases += ["short-write-recovery", "restart-after-kill"]
        db.unlink()
    return cases


def verify(compiler, llvm, output):
    output = output.resolve()
    require(ROOT not in (output, *output.parents), "use an output directory outside the repository")
    output.mkdir(parents=True, exist_ok=False)
    source = output / "source"
    project = source / PROJECT
    for relative in (PROJECT, Path("packages/file_io"), Path("packages/json"),
                     Path("packages/utf8_text"), Path("packages/core_types")):
        shutil.copytree(ROOT / relative, source / relative,
                        ignore=shutil.ignore_patterns(".oxid", "oxid.lock", "counter.db"))
    environment = dict(os.environ, OXID_LLVM_BIN=str(llvm), OXID_CACHE_DIR=str(output / "cache"))
    environment.pop("OXID_PATH", None)
    run([compiler, "check"], project, environment)
    run([compiler, "test"], project, environment, stderr=TEST_REPORT)
    report = {"host": platform.platform(), "compiler_sha256": digest(compiler),
              "interpreter": exercise([compiler, "run", "--"], project, environment, native=False)}

    run([compiler, "lock", "--offline"], project, environment)
    archive = output / "counter-service.oxpkg.tar"
    run([compiler, "package", "--frozen", "--output", archive], project, environment)
    checksum = digest(archive)
    run([compiler, "package", "--verify", archive, "--sha256", checksum], output, environment)
    shutil.move(source, output / "source-before-extraction")
    extracted = output / "unpacked"
    run([compiler, "package", "--extract", archive, "--sha256", checksum, "--output", extracted],
        output, environment)
    project = extracted / "source" / PROJECT
    run([compiler, "test", "--frozen"], project, environment, stderr=TEST_REPORT)
    report["archive_sha256"] = checksum
    builds = {}
    for profile in ("dev", "release"):
        run([compiler, "build", "--frozen", "--profile", profile], project, environment)
        deployed = output / profile
        deployed.mkdir()
        executable = deployed / "counter-service"
        shutil.copy2(project / ".oxid/bin/counter-service", executable)
        body = executable.read_bytes()
        if platform.system() == "Darwin":
            macho(body, 0x1000007 if platform.machine() == "x86_64" else 0x100000C)
        else:
            require(body.startswith(b"\x7fELF\x02\x01\x01")
                    and body[16:20] == linux_native_target.elf_identity(), "wrong host ELF")
        builds[profile] = executable

    shutil.move(extracted, output / "extracted-source")
    for profile, executable in builds.items():
        report[profile] = {"binary_sha256": digest(executable),
                           "cases": exercise([executable], executable.parent, {}, native=True)}
    (output / "result.json").write_text(json.dumps(report, indent=2) + "\n")
    print(f"Counter service passed {sum(len(report[k]['cases']) for k in builds) + len(report['interpreter'])} cases")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("compiler", type=Path)
    parser.add_argument("--llvm-bin", required=True, type=Path)
    parser.add_argument("--output", required=True, type=Path)
    args = parser.parse_args()
    verify(args.compiler.resolve(strict=True), args.llvm_bin.resolve(strict=True), args.output)


if __name__ == "__main__":
    main()
