#!/usr/bin/env python3
"""Check authenticated outbound connections against disposable loopback servers."""
import argparse
import json
import os
from pathlib import Path
import shutil
import socket
import ssl
import subprocess
import tempfile

from verify_counter_service import HOST, digest, require, run, test_identity

SOURCE = r'''
use std::net::connect_tls_ipv4;
use std::net::poll_connect;
use std::time::sleep_millis;
use std::fs::File;
use std::fs::FileStatus;
use std::fs::OpenResult;
use std::fs::write_some;
use std::fs::read_some;
use std::io::WriteSomeStatus;
use std::io::ReadSomeStatus;

fn poll(file: &mut File) -> i32 {
    let result = poll_connect(&mut *file);
    match result {
        FileStatus::Ok => { return 0; },
        FileStatus::Error(code) => { return code; },
    }
}

fn exchange(handle: File) -> i32 {
    let mut file = handle;
    let data = b"q";
    let early = write_some(&mut file, &data);
    match early {
        WriteSomeStatus::Written(n) => { return 1; },
        WriteSomeStatus::Error(e) => { if e != 11 { return 2; } },
    }
    let mut tries = 5000;
    while tries > 0 {
        let result = poll(&mut file);
        if result != 11 {
            if poll(&mut file) != result { return 3; }
            let sent = write_some(&mut file, &data);
            match sent {
                WriteSomeStatus::Written(n) => { if result != 0 || n != 1 { return 4; } },
                WriteSomeStatus::Error(e) => {
                    if result == 71 && e == result { return 71; }
                    return 5;
                },
            }
            let mut reply = b" ";
            while tries > 0 {
                let read = read_some(&mut file, &mut reply);
                match read {
                    ReadSomeStatus::Data(n) => {
                        if n == 1 && reply[0] == 255u8 { return 42; }
                        return 6;
                    },
                    ReadSomeStatus::Error(e) => { if e != 11 { return 7; } },
                    ReadSomeStatus::Eof => { return 8; },
                }
                tries = tries - 1;
                sleep_millis(1);
            }
        }
        tries = tries - 1;
        sleep_millis(1);
    }
    return 9;
}

fn main() -> i32 {
    let address = b"127.0.0.1:PORT";
    let opened = connect_tls_ipv4(&address);
    match opened {
        OpenResult::Opened(file) => { return exchange(file); },
        OpenResult::Error(e) => { return 10; },
        OpenResult::AllocationFailed => { return 11; },
        OpenResult::MemoryLimit => { return 12; },
    }
}
'''


def exercise(listener, command, cwd, env, trust, identity, version, case):
    context = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
    context.minimum_version = context.maximum_version = version
    context.load_cert_chain(identity)
    env = dict(env, SSL_CERT_FILE=str(trust), SSL_CERT_DIR=str(trust.parent / "empty"))
    accepted = case == "trusted"
    with subprocess.Popen(command, cwd=cwd, env=env, stdin=subprocess.DEVNULL,
                          stdout=subprocess.PIPE, stderr=subprocess.PIPE) as child:
        try:
            with listener.accept()[0] as raw:
                raw.settimeout(10)
                if case == "plaintext":
                    # Only a TLS ClientHello may precede authentication.
                    record = raw.recv(5, socket.MSG_WAITALL)
                    require(len(record) == 5 and record[0] == 22, "missing TLS handshake")
                    length = int.from_bytes(record[3:], "big")
                    hello = raw.recv(length, socket.MSG_WAITALL)
                    require(len(hello) == length and hello[:1] == b"\x01", "missing ClientHello")
                    raw.sendall(b"HTTP/1.0 400 Bad Request\r\n\r\n")
                    try:
                        require(not raw.recv(4096), "client sent data after plaintext response")
                    except ConnectionResetError:
                        # A rejected TLS record can close the socket with unread bytes.
                        pass
                else:
                    try:
                        with context.wrap_socket(raw, server_side=True) as secure:
                            require(accepted, "client accepted an invalid server identity")
                            require(secure.recv(1) == b"q", "wrong client request")
                            secure.sendall(b"\xff")
                            require(secure.recv(1) == b"", "missing TLS shutdown")
                    except ssl.SSLError as exc:
                        if accepted or "ALERT" not in str(exc):
                            raise
            stdout, stderr = child.communicate(timeout=15)
        finally:
            if child.poll() is None:
                child.kill()
                child.wait()
    expected = b"42\n" if accepted else b"71\n"
    require(child.returncode == 0 and stdout == expected and not stderr,
            f"{case} {version.name} failed with {child.returncode}, {stdout!r}, {stderr[:500]!r}")
    return f"{version.name}/{case}"


def verify(compiler, llvm, output):
    output.mkdir(parents=True, exist_ok=False)
    env = dict(os.environ, OXID_LLVM_BIN=str(llvm), OXID_CACHE_DIR=str(output / "cache"))
    env.pop("OXID_PATH", None)
    report = {"compiler_sha256": digest(compiler), "cases": {}}
    with socket.socket() as listener, tempfile.TemporaryDirectory() as source, \
            test_identity() as (good, trusted, _), \
            test_identity(address="127.0.0.2") as (wrong, mismatch, _):
        listener.bind((HOST, 0))
        listener.listen(8)
        listener.settimeout(15)
        root = Path(source)
        (root / "main.ox").write_text(SOURCE.replace("PORT", str(listener.getsockname()[1])))
        (root / "oxid.toml").write_text(
            '[project]\nname="client"\nedition="typed-preview"\nentry="main.ox"\n'
            '[build]\nentry-mode="result"\n')
        for profile in ("interpreter", "dev", "release"):
            if profile == "interpreter":
                command, cwd, environment = [compiler, "run"], root, env
            else:
                run([compiler, "build", "--profile", profile], root, env)
                executable = output / profile
                shutil.copy2(root / ".oxid/bin/client", executable)
                command, cwd, environment = [executable], output, dict(env, PATH=str(output / "empty"))
                report[profile + "_sha256"] = digest(executable)
            report["cases"][profile] = [
                exercise(listener, command, cwd, environment, ca, server, version, case)
                for version in (ssl.TLSVersion.TLSv1_2, ssl.TLSVersion.TLSv1_3)
                for case, ca, server in [("trusted", trusted, good), ("untrusted", mismatch, good),
                                         ("wrong-ip", mismatch, wrong), ("plaintext", trusted, good)]
            ]
            print(profile, report["cases"][profile], flush=True)
    require(report["compiler_sha256"] == digest(compiler), "compiler changed during TLS checks")
    (output / "result.json").write_text(json.dumps(report, indent=2) + "\n")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("compiler", type=Path)
    parser.add_argument("--llvm-bin", type=Path, required=True)
    parser.add_argument("--output", type=Path, required=True)
    args = parser.parse_args()
    verify(args.compiler.resolve(), args.llvm_bin.resolve(), args.output.resolve())
