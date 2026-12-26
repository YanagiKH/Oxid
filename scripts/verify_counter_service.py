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
import ssl
import sqlite3
import tempfile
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


def exchange(port, body=None, path="/counter", context=None):
    conn = (http.client.HTTPSConnection(HOST, port, timeout=10, context=context)
            if context else http.client.HTTPConnection(HOST, port, timeout=10))
    try:
        if body is None:
            conn.request("GET", path)
        else:
            conn.request("PUT", path, json.dumps(body), {"Content-Type": "application/json"})
        return response(conn.getresponse())
    finally:
        conn.close()


def metrics(port, context=None, **expected):
    status, counts = exchange(port, path="/metrics", context=context)
    require(status == 200 and set(counts) == {"reads", "updates", "conflicts", "busy",
                                             "timeouts", "active", "peak", "db_active", "db_peak", "db_waits"},
            f"invalid metrics response: {counts}")
    require(all(type(n) is int and n >= 0 for n in counts.values()), "invalid counter")
    require(1 <= counts["active"] <= counts["peak"] <= 8, f"incorrect connection counts: {counts}")
    require(0 <= counts["db_active"] <= counts["db_peak"] <= 4, f"invalid pool counts: {counts}")
    for key, value in expected.items():
        require(counts[key] == value, f"{key} expected {value}, got {counts[key]}")
    return counts


def update(port, expected, value, context=None):
    return exchange(port, {"expected": expected, "value": value}, context=context)


def read_value(port, expected, context=None):
    result = exchange(port, context=context)
    require(result == (200, {"value": expected}), f"expected {expected}, got {result}")


def short_write():
    # Permit the initial record and only 21 bytes of the following one.
    signal.signal(signal.SIGXFSZ, signal.SIG_IGN)
    _, hard = resource.getrlimit(resource.RLIMIT_FSIZE)
    resource.setrlimit(resource.RLIMIT_FSIZE, (61, hard))


@contextmanager
def serving(command, cwd, env, initial, signum=signal.SIGTERM, limit=False, identity=None, context=None,
            sqlite=False, processes=None):
    port = free_port()
    args = [*command, str(port)]
    if sqlite:
        args.append("--sqlite")
    if identity:
        args += ["--tls", identity]
    with subprocess.Popen(args, cwd=cwd, env=env, stdin=subprocess.DEVNULL,
                          preexec_fn=short_write if limit else None,
                          stdout=subprocess.PIPE, stderr=subprocess.PIPE) as child:
        try:
            deadline = time.monotonic() + 30
            while True:
                if child.poll() is not None:
                    raise ValueError(f"service failed at startup ({child.returncode}): {child.stderr.read()!r}")
                try:
                    read_value(port, initial, context)
                    break
                except ConnectionRefusedError:
                    require(time.monotonic() < deadline, "server did not start")
                    time.sleep(.025)
            if processes is not None:
                processes.append(child)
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


def race(port, current, context=None):
    gate = threading.Barrier(8, timeout=10)

    def submit(value):
        gate.wait()
        return value, update(port, current, value, context)

    with ThreadPoolExecutor(max_workers=8) as pool:
        results = list(pool.map(submit, range(101, 109)))
    winners = [value for value, (code, _) in results if code == 200]
    require(len(winners) == 1, f"expected one successful writer: {results}")
    winner = winners[0]
    for proposed, result in results:
        require(result == (200 if proposed == winner else 409, {"value": winner}),
                f"incorrect concurrent update response: {results}")
    read_value(port, winner, context)
    return winner


def oversized_body(port):
    # Leave more than one read buffer pending when the server rejects the
    # headers. A reset after the response is also a failure.
    content = b"x" * 16384
    headers = (b"PUT /counter HTTP/1.1\r\nHost: localhost\r\n"
               b"Content-Length: 16384\r\nConnection: close\r\n\r\n")
    with socket.create_connection((HOST, port), timeout=5) as client:
        client.sendall(headers + content)
        client.shutdown(socket.SHUT_WR)
        reply = http.client.HTTPResponse(client)
        reply.begin()
        require(response(reply) == (413, {"error": True}), "missing oversized request response")
        require(client.recv(1) == b"", "expected an orderly close after 413")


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


@contextmanager
def test_identity(days=1, *, address=HOST, dns=None):
    # Never copy private keys into the source package or the uploaded evidence.
    with tempfile.TemporaryDirectory(prefix="oxid-test-") as folder:
        root = Path(folder)
        cert = root / "cert.pem"
        key = root / "key.pem"
        identity = root / "server.pem"
        subprocess.run(["openssl", "req", "-x509", "-newkey", "rsa:2048", "-nodes",
                        "-keyout", key, "-out", cert, "-days", str(days), "-subj", "/CN=localhost",
                        "-addext", f"subjectAltName=IP:{address}" if dns is None else f"subjectAltName=DNS:{dns}"], check=True, capture_output=True,
                       stdin=subprocess.DEVNULL, timeout=30)
        identity.write_bytes(cert.read_bytes() + key.read_bytes())
        yield identity, cert, key


def secure_requests(command, cwd, env):
    with test_identity() as (identity, cert, key):
        for invalid in (key, cert, cert.parent / "missing.pem"):
            run([*command, str(free_port()), "--tls", invalid], cwd, env, 78,
                b"Cannot enable HTTPS. Check OpenSSL 3 and the PEM certificate and private key.\n")
        trust = ssl.create_default_context(cafile=str(cert))
        with serving(command, cwd, env, 0, identity=identity, context=trust) as port:
            # An unfinished handshake must not prevent other requests.
            with socket.create_connection((HOST, port), timeout=10) as stalled:
                stalled.sendall(b"\x16\x03")
                for version in (ssl.TLSVersion.TLSv1_2, ssl.TLSVersion.TLSv1_3):
                    exact = ssl.create_default_context(cafile=str(cert))
                    exact.minimum_version = exact.maximum_version = version
                    read_value(port, 0, exact)
                try:
                    exchange(port, context=ssl.SSLContext(ssl.PROTOCOL_TLS_CLIENT))
                except ssl.SSLCertVerificationError:
                    pass
                else:
                    raise ValueError("an untrusted certificate was accepted")
                try:
                    exchange(port)
                except (http.client.RemoteDisconnected, ConnectionResetError):
                    pass
                else:
                    raise ValueError("TLS endpoint allowed a plaintext request")
                require(update(port, 0, 100, trust) == (200, {"value": 100}), "HTTPS update failed")
            winner = race(port, 100, trust)
            metrics(port, trust, updates=2, conflicts=7, busy=0)
        with serving(command, cwd, env, winner, identity=identity, context=trust) as port:
            metrics(port, trust, reads=1, updates=0, conflicts=0, busy=0)
    (cwd / "counter.db").unlink()
    return ["tls-invalid-identity", "tls-1.2", "tls-1.3", "tls-incomplete-handshake",
            "tls-untrusted-certificate", "tls-reject-plaintext", "https-update",
            "https-eight-simultaneous-updates", "https-restart", "https-metrics"]


def pooled_requests(command, cwd, env):
    # Open seven incomplete requests first. Pause our test server while sending
    # the last bytes so the requests become runnable together on slow CI hosts.
    children = []
    with serving(command, cwd, env, 0, sqlite=True, processes=children) as port:
        server = children[0]
        metrics(port, reads=1, db_peak=1, db_active=0, db_waits=0)

        def batch(request):
            with ExitStack() as stack:
                clients = [stack.enter_context(socket.create_connection((HOST, port), timeout=10))
                           for _ in range(7)]
                for client in clients:
                    client.setsockopt(socket.IPPROTO_TCP, socket.TCP_NODELAY, 1)
                    client.sendall(request[:-1])
                metrics(port, active=8)
                server.send_signal(signal.SIGSTOP)
                try:
                    pid, status = os.waitpid(server.pid, os.WUNTRACED)
                    require(pid == server.pid and os.WIFSTOPPED(status), "server did not pause")
                    for client in clients:
                        client.sendall(request[-1:])
                finally:
                    server.send_signal(signal.SIGCONT)
                replies = []
                for client in clients:
                    reply = http.client.HTTPResponse(client)
                    reply.begin()
                    replies.append(response(reply))
                return replies

        reads = batch(b"GET /counter HTTP/1.1\r\nHost: localhost\r\n\r\n")
        require(reads == [(200, {"value": 0})] * 7, f"pooled read failed: {reads}")
        observed = metrics(port, reads=8, db_peak=3, db_active=0)
        require(observed["db_waits"] > 0, "a fourth reader did not wait for a connection")
        data = b'{"expected":0,"value":37}'
        updates = batch(b"PUT /counter HTTP/1.1\r\nHost: localhost\r\nContent-Type: application/json\r\n"
                        + b"Content-Length: %d\r\n\r\n" % len(data) + data)
        require(updates.count((200, {"value": 37})) == 1 and updates.count((409, {"value": 37})) == 6,
                f"writers did not serialize: {updates}")
        final = metrics(port, db_peak=3, db_active=0, updates=1, conflicts=6, busy=0)
        require(final["db_waits"] > observed["db_waits"], "writers never queued")
        read_value(port, 37)
        require(update(port, 37, 0) == (200, {"value": 0}), "database was not reusable")
    return ["sqlite-read-pool", "sqlite-writer-queue", "sqlite-reuse-after-exhaustion"]


def interrupted_transaction(command, cwd, env):
    """Stop the service after SQLite writes the journal but before it can commit."""
    database = cwd / "counter.sqlite3"
    journal = cwd / "counter.sqlite3-journal"
    children = []
    with test_identity() as (identity, cert, _):
        trust = ssl.create_default_context(cafile=str(cert))
        options = {"identity": identity, "context": trust, "sqlite": True}
        with ThreadPoolExecutor(max_workers=1) as pool:
            with serving(command, cwd, env, 0, signum=signal.SIGKILL, processes=children, **options) as port:
                server = children[0]
                require(update(port, 0, 41, trust) == (200, {"value": 41}), "initial commit failed")
                reader = sqlite3.connect(database, isolation_level=None, timeout=2)
                try:
                    reader.execute("BEGIN")
                    require(reader.execute("SELECT value FROM counter").fetchone() == (41,), "wrong baseline")
                    # A shared read lock allows the writer to journal a change but
                    # prevents it from updating the main database file.
                    for _ in range(10):
                        paused = False
                        future = pool.submit(update, port, 41, 99, trust)
                        deadline = time.monotonic() + 5
                        while not future.done():
                            require(time.monotonic() < deadline, "no write observed")
                            try:
                                pending = journal.stat().st_size > 512
                            except FileNotFoundError:
                                pending = False
                            if not pending:
                                time.sleep(.0005)
                                continue
                            server.send_signal(signal.SIGSTOP)
                            pid, status = os.waitpid(server.pid, os.WUNTRACED)
                            require(pid == server.pid and os.WIFSTOPPED(status), "server did not pause")
                            if journal.exists() and journal.stat().st_size > 512 and not future.done():
                                paused = True
                                break
                            server.send_signal(signal.SIGCONT)
                        if paused:
                            break
                        require(future.result() == (503, {"error": True}), "unexpected blocked commit")
                    else:
                        raise ValueError("could not interrupt an in-flight SQLite update")
                    server.kill()
                    require(server.wait(timeout=5) == -signal.SIGKILL, "server did not stop")
                    require(journal.stat().st_size > 512, "no interrupted journal")
                    try:
                        future.result(timeout=5)
                    except (ConnectionError, http.client.RemoteDisconnected, ssl.SSLEOFError):
                        pass
                    else:
                        raise ValueError("interrupted request returned a response")
                finally:
                    reader.close()
        with serving(command, cwd, env, 41, **options) as port, ThreadPoolExecutor(max_workers=1) as pool:
            # A short transaction in another process may delay publication.
            # Once it ends, the pending update must commit exactly once.
            reader = sqlite3.connect(database, isolation_level=None, timeout=2)
            try:
                reader.execute("BEGIN")
                require(reader.execute("SELECT value FROM counter").fetchone() == (41,), "lost commit")
                pending = pool.submit(update, port, 41, 42, trust)
                deadline = time.monotonic() + 5
                while not journal.exists():
                    require(not pending.done() and time.monotonic() < deadline, "no pending journal")
                    time.sleep(.001)
                time.sleep(.06)
                reader.execute("ROLLBACK")
            finally:
                reader.close()
            require(pending.result(timeout=5) == (200, {"value": 42}), "write failed after crash")
            metrics(port, trust, updates=1, busy=0, timeouts=0)
        check = sqlite3.connect(database.as_uri() + "?mode=ro", uri=True, timeout=2)
        try:
            require(check.execute("PRAGMA integrity_check").fetchall() == [("ok",)], "bad recovery")
            require(check.execute("SELECT id,value FROM counter").fetchall() == [(1, 42)], "lost commit")
        finally:
            check.close()
    database.unlink()
    return ["sqlite-kill-during-update", "sqlite-restart-after-interruption", "sqlite-short-reader-lock"]


def database_requests(command, cwd, env, native):
    database = cwd / "counter.sqlite3"
    with test_identity() as (identity, cert, _):
        trust = ssl.create_default_context(cafile=str(cert))
        options = {"identity": identity, "context": trust, "sqlite": True}
        with serving(command, cwd, env, 0, **options) as first:
            require(database.exists() and not (cwd / "counter.db").exists(), "wrong storage backend")
            with serving(command, cwd, env, 0, **options) as second:
                require(update(first, 0, 1, trust) == (200, {"value": 1}), "initial transaction failed")
                read_value(second, 1, trust)
                require(update(second, 0, 2, trust) == (409, {"value": 1}), "stale process update")
                db = sqlite3.connect(database, isolation_level=None, timeout=2)
                try:
                    db.execute("BEGIN IMMEDIATE")
                    db.execute("UPDATE counter SET value = 123")
                    read_value(first, 1, trust)
                    require(update(second, 1, 4, trust) == (503, {"error": True}), "writer lock ignored")
                    db.execute("ROLLBACK")
                    db.execute("BEGIN")
                    require(db.execute("SELECT value FROM counter").fetchone() == (1,), "incorrect row")
                    require(update(first, 1, 9, trust) == (503, {"error": True}), "commit lock ignored")
                    db.execute("ROLLBACK")
                    read_value(second, 1, trust)
                    require(update(first, 1, 2147483647, trust) == (200, {"value": 2147483647}),
                            "failed update after rollback")
                    require(db.execute("SELECT value FROM counter").fetchone() == (2147483647,),
                            "SQLite reader did not observe committed value")
                finally:
                    db.close()
                metrics(first, trust, busy=1, conflicts=0, updates=2)
                metrics(second, trust, busy=1, conflicts=1, updates=0)
                gate = threading.Barrier(2, timeout=10)

                def write(arguments):
                    port, expected, value = arguments
                    gate.wait()
                    return update(port, expected, value, trust)

                current = 2147483647
                with ThreadPoolExecutor(max_workers=2) as pool:
                    for i in range(32 if native else 1):
                        proposals = [(first, current, i * 2 + 1), (second, current, i * 2 + 2)]
                        replies = list(pool.map(write, proposals))
                        winners = [body["value"] for code, body in replies if code == 200]
                        require(len(winners) == 1, f"lost update: {replies}")
                        current = winners[0]
                        for (_, _, proposed), reply in zip(proposals, replies):
                            if reply[0] == 200:
                                require(reply == (200, {"value": proposed}), f"wrong update: {reply}")
                            else:
                                require(reply in [(409, {"value": current}), (503, {"error": True})],
                                        f"invalid concurrent response: {reply}")
                read_value(first, current, trust)
                read_value(second, current, trust)
        with serving(command, cwd, env, current, **options) as port:
            require(update(port, current, 0, trust) == (200, {"value": 0}), "reset failed")
    additional = pooled_requests(command, cwd, env) if native else []
    db = sqlite3.connect(database)
    try:
        require(db.execute("PRAGMA integrity_check").fetchall() == [("ok",)], "database integrity failed")
        require(db.execute("SELECT id,value FROM counter").fetchall() == [(1, 0)], "unexpected rows")
    finally:
        db.close()
    database.write_bytes(b"not an SQLite database")
    run([*command, str(free_port()), "--sqlite"], cwd, env, 74,
        b"Cannot use counter.sqlite3. Check SQLite support, permissions and available resources.\n")
    require(database.read_bytes() == b"not an SQLite database", "damaged database was overwritten")
    database.unlink()
    return ["sqlite-https", "sqlite-isolation", "sqlite-conflict", "sqlite-busy-writer",
            "sqlite-commit-rollback", "sqlite-second-reader", "sqlite-two-process-writers",
            "sqlite-restart", "sqlite-integrity", "sqlite-corrupt-database", "sqlite-process-metrics"] + additional


def exercise(command, cwd, env, native):
    cases = []
    db = cwd / "counter.db"
    for args in (["0"], ["65536"], ["abc"], ["1", "2"], ["1", "--tls", ""], ["1", "--ssl", "unknown"]):
        run([*command, *args], cwd, env, 64, b"Usage: counter-service [PORT [--sqlite] [--tls IDENTITY.pem]]\n")
    require(not db.exists(), "invalid arguments created a database")
    cases.append("invalid-ports")
    with ExitStack() as shutdown:
        with serving(command, cwd, env, 0) as port:
            run([*command, str(free_port())], cwd, env, 73,
                b"Cannot open counter.db. Check permissions and stop other instances.\n")
            metrics(port, reads=1, updates=0, conflicts=0, busy=0, timeouts=0, db_active=0, db_peak=0, db_waits=0)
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
            metrics(port, reads=3, updates=2, conflicts=8, busy=0)
            cases += ["eight-simultaneous-updates", "metrics"]
            if native:
                oversized_body(port)
                cases.append("oversized-body-orderly-close")
                connections(port, winner)
                metrics(port, peak=8, timeouts=1)
                cases.append("metrics-timeout")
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
    if platform.system() == "Linux":
        cases += secure_requests(command, cwd, env)
        cases += database_requests(command, cwd, env, native)
        if native:
            cases += interrupted_transaction(command, cwd, env)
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
                        ignore=shutil.ignore_patterns(".oxid", "oxid.lock", "counter.db", "counter.sqlite3*"))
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
