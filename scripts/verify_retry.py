#!/usr/bin/env python3
"""Exercise Linux child ownership in a project and two relocated native builds."""
import argparse
import json
import os
from pathlib import Path
import shutil
import signal
import subprocess
import sys
import time

from verify_file_worker import ROOT, digest, require, run

PROJECT = ROOT / "apps/retry"
PYTHON = str(Path(sys.executable).resolve(strict=True))
TEST_REPORT = b'test "options": ok (exit status: 0)\ntests: 1 passed; 0 failed\n'
USAGE = b"Usage: retry [--attempts N] [--delay-ms N] [--timeout-ms N] -- /path/to/program [args...]\n"


def cancelled(command, cwd, env, signum, ignore):
    ready = cwd / "ready"
    finished = cwd / "finished"
    ready.unlink(missing_ok=True)
    finished.unlink(missing_ok=True)
    script = """
import os, signal, time
def stop(sig, frame):
    open('finished', 'w').close()
    raise SystemExit(0)
signal.signal(signal.SIGTERM, %s)
with open('ready', 'a') as f:
    print(os.getpid(), file=f)
time.sleep(15)
""" % ("signal.SIG_IGN" if ignore else "stop")
    child = subprocess.Popen([*command, "--attempts", "3", "--", PYTHON, "-I", "-S", "-c", script],
                             cwd=cwd, env=env, stdin=subprocess.DEVNULL,
                             stdout=subprocess.PIPE, stderr=subprocess.PIPE)
    try:
        deadline = time.monotonic() + 10
        while not ready.exists() or not ready.read_bytes().endswith(b"\n"):
            require(child.poll() is None and time.monotonic() < deadline, "child was not ready")
            time.sleep(0.01)
        child.send_signal(signum)
        out, err = child.communicate(timeout=5)
        require(child.returncode == 130 and not out and not err, f"cancellation: {child.returncode}, {err!r}")
        pids = ready.read_text().splitlines()
        require(len(pids) == 1 and not Path(f"/proc/{int(pids[0])}").exists(), "child survived cancellation or retried")
        require(finished.exists() != ignore, "termination grace period not observed")
    finally:
        if child.poll() is None:
            child.kill()
            child.wait()


def exercise(command, cwd, env):
    cases = []

    def check(label, args, **kwargs):
        run([*command, *args], cwd, env, **kwargs)
        cases.append(label)

    check("help", ["--help"], stdout=USAGE)
    for label, invalid in [
        ("empty", []), ("relative", ["--", "echo"]), ("missing", ["--"]),
        ("zero-attempts", ["--attempts", "0", "--", "/bin/true"]),
        ("duplicate", ["--delay-ms", "0", "--delay-ms", "1", "--", "/bin/true"]),
        ("overflow", ["--timeout-ms", "2147483648", "--", "/bin/true"]),
        ("too-many", ["--", "/bin/true", *([""] * 65)]),
        ("too-long", ["--", "/bin/true", "a" * 4086]),
    ]:
        check(label, invalid, status=64, stderr=USAGE, stdout=b"")
    check("argument-limit", ["--", "/bin/true", *([""] * 64)], stdout=b"")
    check("byte-limit", ["--", "/bin/true", "a" * 4085], stdout=b"")
    check("not-found", ["--", "/no/such/oxid/executable"], status=127, stdout=b"",
          stderr=b"retry: could not start the command\n")
    check("cannot-execute", ["--", "/"], status=126, stdout=b"",
          stderr=b"retry: could not start the command\n")
    check("argument-boundaries", ["--", "/usr/bin/printf", "<%s>\\n", "a b", "", "$HOME;*", "水"],
          stdout="<a b>\n<>\n<$HOME;*>\n<水>\n".encode())
    check("binary-stdio", ["--", "/bin/cat"], payload=bytes(range(256)), stdout=bytes(range(256)))
    check("exit-code", ["--", "/bin/false"], status=1, stdout=b"")
    check("signal", ["--", PYTHON, "-I", "-S", "-c", "import os; os.kill(os.getpid(), 15)"],
          status=143, stdout=b"")
    check("attempt-limit", ["--attempts", "3", "--delay-ms", "0", "--", "/bin/sh", "-c",
                            "echo attempt >&2; exit 7"], status=7, stderr=b"attempt\n" * 3, stdout=b"")
    start = time.monotonic()
    check("recover", ["--attempts", "4", "--delay-ms", "125", "--", "/bin/sh", "-c",
                      "if test -f second; then echo OK; exit 0; fi; : > second; echo failed; exit 3"],
          stdout=b"failed\nOK\n")
    require(time.monotonic() - start >= 0.12, "retry delay was skipped")
    start = time.monotonic()
    check("timeout", ["--timeout-ms", "100", "--", "/bin/sleep", "10"], status=124, stdout=b"")
    require(0.09 <= time.monotonic() - start < 5, "timeout was not enforced")
    with (cwd / "private").open("w") as private:
        fd = private.fileno()
        probe = f"import os; fd={fd}; p='/proc/self/fd/'+str(fd); raise SystemExit(int(os.path.exists(p) and os.path.samefile(p, 'private')))"
        result = subprocess.run([*command, "--", PYTHON, "-I", "-S", "-c", probe],
                                pass_fds=(fd,), cwd=cwd, env=env, capture_output=True, timeout=10)
        require(result.returncode == 0 and not result.stdout and not result.stderr, "descriptor inherited")
        cases.append("private-descriptor")
    cancelled(command, cwd, env, signal.SIGINT, False)
    cancelled(command, cwd, env, signal.SIGTERM, True)
    return cases + ["graceful-stop", "forced-stop"]


def verify(compiler, llvm, output):
    output = output.resolve()
    require(ROOT not in (output, *output.parents), "choose an output directory outside the repository")
    output.mkdir(parents=True, exist_ok=False)
    project = output / "retry"
    shutil.copytree(PROJECT, project, ignore=shutil.ignore_patterns("oxid.lock", ".oxid"))
    env = dict(os.environ, OXID_LLVM_BIN=str(llvm), OXID_CACHE_DIR=str(output / "cache"))
    env.pop("OXID_PATH", None)
    run([compiler, "check"], project, env)
    run([compiler, "test"], project, env, stderr=TEST_REPORT)
    run([compiler, "lock", "--offline"], project, env)
    archive = output / "retry.oxpkg.tar"
    run([compiler, "package", "--frozen", "--output", archive], project, env)
    checksum = digest(archive)
    run([compiler, "package", "--verify", archive, "--sha256", checksum], output, env)
    report = {"compiler_sha256": digest(compiler), "archive_sha256": checksum,
              "interpreter": exercise([compiler, "run", "--frozen", "--"], project, env)}
    shutil.rmtree(project)
    unpacked = output / "unpacked"
    run([compiler, "package", "--extract", archive, "--sha256", checksum, "--output", unpacked], output, env)
    manifests = list(unpacked.rglob("oxid.toml"))
    require(len(manifests) == 1, "expected one application manifest")
    project = manifests[0].parent
    run([compiler, "test", "--frozen"], project, env, stderr=TEST_REPORT)
    for profile in ["dev", "release"]:
        run([compiler, "build", "--frozen", "--profile", profile], project, env)
        (output / profile).mkdir()
        shutil.copy2(project / ".oxid/bin/retry", output / profile / "retry")
    shutil.rmtree(unpacked)
    for profile in ["dev", "release"]:
        executable = output / profile / "retry"
        report[profile] = {"binary_sha256": digest(executable), "cases": exercise([executable], executable.parent, {})}
    (output / "result.json").write_text(json.dumps(report, indent=2) + "\n")
    total = len(report["interpreter"]) + sum(len(report[key]["cases"]) for key in ["dev", "release"])
    print(f"Retry passed {total} cases")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("compiler", type=Path)
    parser.add_argument("--llvm-bin", type=Path, required=True)
    parser.add_argument("--output", type=Path, required=True)
    args = parser.parse_args()
    verify(args.compiler.resolve(strict=True), args.llvm_bin.resolve(strict=True), args.output)
