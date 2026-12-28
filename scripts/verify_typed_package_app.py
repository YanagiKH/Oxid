#!/usr/bin/env python3
"""Check the real byte-count package application against independent byte oracles.

The optional native mode also rebuilds edited dependencies, preserves a previous
executable on a failed build, and runs a deployed executable after deleting the
copied source tree.
"""
import argparse
import hashlib
import json
import os
from pathlib import Path
import selectors
import shutil
import subprocess
import sys
import time

ROOT = Path(__file__).resolve().parents[1]
APPLICATION = ROOT / "apps/byte-count"
CASES = (
    ("empty", b""),
    ("one-byte", b"x"),
    ("newline", b"\n"),
    ("text", b"hello\nworld\n"),
    ("unterminated", b"first\nlast"),
    ("short-chunk", b"\n" * 31),
    ("full-chunk", b"\n" * 32),
    ("next-chunk", b"\n" * 33),
    ("binary", bytes(range(256))),
    ("many-chunks", (b"abc\x00\xff\n" * 257) + b"tail"),
)


def require(condition, message):
    if not condition:
        raise ValueError(message)


def digest(path):
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def save(path, value):
    path.write_text(json.dumps(value, indent=2, sort_keys=True) + "\n")


def expected(payload, multiplier=1):
    return f"{payload.count(bytes([10])) * multiplier} {len(payload)}\n".encode()


class Runner:
    def __init__(self, output, compiler, report):
        self.output, self.compiler, self.report = output, compiler, report
        self.commands = report["commands"] = []

    def command(self, name, argv, cwd, payload=b"", failure=False, env=None):
        directory = self.output / name
        directory.mkdir()
        (directory / "stdin.bin").write_bytes(payload)
        row = {"name": name, "argv": [str(a) for a in argv], "cwd": str(cwd),
               "environment_overrides": env or {}, "expected_failure": failure,
               "stdin_sha256": digest(directory / "stdin.bin"), "status": "running"}
        self.commands.append(row)
        started = time.monotonic()
        try:
            result = subprocess.run(row["argv"], cwd=cwd, input=payload, capture_output=True,
                                    env={**os.environ, **(env or {})}, timeout=180)
            (directory / "stdout.bin").write_bytes(result.stdout)
            (directory / "stderr.bin").write_bytes(result.stderr)
            row.update(exit_code=result.returncode, stdout_sha256=digest(directory / "stdout.bin"),
                       stderr_sha256=digest(directory / "stderr.bin"))
            require(result.returncode != 0 if failure else result.returncode == 0,
                    name + ": unexpected exit status; inspect " + str(directory))
            row["status"] = "passed"
            return result
        except (OSError, ValueError, subprocess.TimeoutExpired) as error:
            row.update(status="failed", error=str(error))
            raise
        finally:
            row["elapsed_seconds"] = time.monotonic() - started
            save(directory / "command.json", row)

    def cases(self, prefix, argv, cwd, multiplier=1, env=None):
        for name, payload in CASES:
            result = self.command(prefix + "-" + name, argv, cwd, payload, env=env)
            require(result.stdout == expected(payload, multiplier) and not result.stderr,
                    prefix + "-" + name + ": byte oracle mismatch")

    def session(self, original, changed):
        project = self.output / "byte-count"
        self.command("session-new", [self.compiler, "new", project.name, "--edition", "typed-preview"], self.output)
        self.command("session-smoke", [self.compiler, "test"], project)
        for directory in ("src", "tests", "packages"):
            shutil.copytree(APPLICATION / directory, project / directory, dirs_exist_ok=True,
                            ignore=shutil.ignore_patterns(".oxid", "oxid.lock"))
        manifest = project / "oxid.toml"
        template = manifest.read_text()
        smoke = 'smoke = "tests/smoke.ox"'
        require(template.count(smoke) == 1, "new project must declare its smoke test")
        manifest.write_text(template.replace(smoke, 'counts = "tests/counts.ox"') +
                            '\n[dependencies]\ncounts = "packages/counts"\nreport = "packages/report"\n')
        self.cases("session-run", [self.compiler, "run"], project)
        dependency = project / "packages/counts/src/lib.ox"
        executable = project / ".oxid/bin/byte-count"
        command = [self.compiler, "build", "--session", "--reproducible", "--message-format=json"]
        log = self.report["build_session"] = []
        stderr = self.output / "session.stderr"
        with stderr.open("wb") as errors, subprocess.Popen(
                command, cwd=project, stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=errors) as child:
            try:
                def response(parsed, reused, functions, cache):
                    # Use the pipe directly so a buffered reader cannot hide a
                    # complete event from the timeout check.
                    deadline = time.monotonic() + 180
                    payload = bytearray()
                    with selectors.DefaultSelector() as selector:
                        selector.register(child.stdout, selectors.EVENT_READ)
                        while True:
                            remaining = deadline - time.monotonic()
                            require(remaining > 0 and selector.select(remaining), "session build timed out")
                            block = os.read(child.stdout.fileno(), 65536)
                            require(block and len(payload) + len(block) <= 1024 * 1024,
                                    "incomplete or excessive build output")
                            payload.extend(block)
                            if payload.endswith(b"\n"):
                                rows = [json.loads(line) for line in payload.splitlines()]
                                if rows[-1].get("kind") == "build-session":
                                    break
                    log.append(rows)
                    save(self.output / "session.json", log)
                    require(rows[-1] == {"schema_version": 1, "edition": "typed-preview",
                            "kind": "build-session", "success": cache is not None,
                            "parsed_modules": parsed, "reused_modules": reused,
                            "reused_graphs": int(parsed == 0 and cache == "hit"),
                            "reused_functions": functions},
                            "unexpected module, function or verified graph reuse or session status")
                    events = [row["status"] for row in rows if row.get("kind") == "build-cache"]
                    require(events == ([] if cache is None else [cache]), "unexpected native object reuse")
                    if cache is None:
                        require(any(row.get("kind") == "diagnostic" and row.get("severity") == "error"
                                    for row in rows), "edited private API was not rejected")
                    return digest(executable)

                def rebuild(source, parsed, reused, functions, cache):
                    dependency.write_text(source)
                    child.stdin.write(b"\n")
                    child.stdin.flush()
                    return response(parsed, reused, functions, cache)

                # The program has eight functions. Editing the body of observe keeps
                # the other seven type checks. The private call fails before type
                # checking, so restoring the source reuses all eight.
                first = response(3, 0, 0, "miss")
                require(rebuild(original, 0, 3, 0, "hit") == first, "warm build changed executable")
                updated = rebuild(changed, 1, 2, 7, "miss")
                require(updated != first, "same-size dependency edit was ignored")
                private = changed.replace("pub fn observe(", "fn observe(")
                require(private != changed, "visibility edit location changed")
                require(rebuild(private, 1, 2, 0, None) == updated, "failed build replaced executable")
                require(rebuild(changed, 1, 2, 8, "hit") == updated, "restored source changed executable")
                child.stdin.close()
                require(child.wait(timeout=10) == 0 and not child.stdout.read() and not stderr.read_bytes(),
                        "unclean session exit")
            finally:
                if child.poll() is None:
                    child.kill()
                    child.wait()
        # The changed counting rule must fail the original test, then pass
        # when the declared test uses the new expected line counts.
        test = project / "tests/counts.ox"
        check = [self.compiler, "test", "--message-format=json"]
        failure = self.command("session-original-test", check, project, failure=True)
        results = [json.loads(line) for line in failure.stdout.splitlines()]
        require(any(row.get("kind") == "test-result" and row.get("name") == "counts"
                    and row.get("exit_status") == 2 and row.get("success") is False for row in results),
                "the original test missed the change to line counting")
        original_test = test.read_text()
        expected_lines = "line_count(&totals) != 2"
        require(original_test.count(expected_lines) == 3, "line count expectations changed")
        test.write_text(original_test.replace(expected_lines, "line_count(&totals) != 4"))
        passed = self.command("session-updated-test", check, project)
        results = [json.loads(line) for line in passed.stdout.splitlines()]
        require(any(row.get("kind") == "test-result" and row.get("name") == "counts"
                    and row.get("exit_status") == 0 and row.get("success") is True for row in results),
                "the updated test failed after rebuilding")
        deploy = self.output / "session-deployment"
        deploy.mkdir()
        published = deploy / "byte-count"
        shutil.copy2(executable, published)
        shutil.rmtree(project / ".oxid")
        self.command("session-clean", [self.compiler, "build", "--reproducible"], project)
        require(digest(executable) == digest(published) == updated, "incremental and clean executable bytes differ")
        self.command("session-lock", [self.compiler, "lock", "--offline"], project)
        archive = self.output / "byte-count.oxpkg.tar"
        self.command("session-package", [self.compiler, "package", "--frozen", "--output", archive], project)
        checksum = self.report["session_package_sha256"] = digest(archive)
        shutil.rmtree(project)
        restored = self.output / "session-restored"
        self.command("session-extract", [self.compiler, "package", "--extract", archive,
                                         "--sha256", checksum, "--output", restored], self.output)
        self.command("session-offline-test", [self.compiler, "test", "--frozen"], restored / "source")
        self.command("session-offline-build", [self.compiler, "build", "--frozen", "--reproducible"],
                     restored / "source")
        require(digest(restored / "source/.oxid/bin/byte-count") == updated, "offline rebuild changed executable")
        shutil.rmtree(restored)
        self.cases("session-deployed", [published], deploy, multiplier=2, env={"PATH": ""})
        self.report["session_executable_sha256"] = digest(published)

    def check(self, native):
        project = self.output / "application"
        shutil.copytree(APPLICATION, project, ignore=shutil.ignore_patterns(".oxid", "oxid.lock"))
        self.command("check", [self.compiler, "check"], project)
        tested = self.command("test", [self.compiler, "test", "--message-format=json"], project)
        rows = [json.loads(line) for line in tested.stdout.splitlines() if line.strip()]
        results = [row for row in rows if row.get("kind") == "test-result"]
        summaries = [row for row in rows if row.get("kind") == "test-summary"]
        require(len(rows) == 2 and len(results) == len(summaries) == 1
                and results[0].get("name") == "counts" and results[0].get("success") is True
                and results[0].get("exit_status") == 0 and summaries[0].get("success") is True
                and summaries[0].get("passed") == 1 and summaries[0].get("failed") == 0
                and not tested.stderr, "declared application test did not pass")
        self.cases("interpreted", [self.compiler, "run"], project)
        if not native:
            return
        self.command("build", [self.compiler, "build"], project)
        executable = project / ".oxid/bin/byte-count"
        require(executable.read_bytes().startswith(b"\x7fELF"), "build must produce a native ELF")
        self.report["initial_executable_sha256"] = digest(executable)
        self.cases("native", [executable], project)

        # A real dependency edit must reach both execution paths and the next
        # managed build. Double newline counting while retaining the byte oracle.
        dependency = project / "packages/counts/src/lib.ox"
        original = dependency.read_text()
        old = "totals.lines = totals.lines + 1;"
        require(original.count(old) == 1, "dependency edit location changed")
        changed = original.replace(old, "totals.lines = totals.lines + 2;")
        self.session(original, changed)
        dependency.write_text(changed)
        self.cases("edited-interpreted", [self.compiler, "run"], project, multiplier=2)
        self.command("rebuild", [self.compiler, "build"], project)
        rebuilt = digest(executable)
        require(rebuilt != self.report["initial_executable_sha256"], "dependency edit did not change executable")
        self.report["edited_executable_sha256"] = rebuilt
        self.cases("edited-native", [executable], project, multiplier=2)

        dependency.write_text(changed + "\nfn broken(\n")
        failed = self.command("failed-build", [self.compiler, "build", "--message-format=json"],
                              project, failure=True)
        rejected = [json.loads(line) for line in failed.stdout.splitlines() if line.strip()]
        require(failed.returncode == 1 and not failed.stderr
                and any(row.get("kind") == "diagnostic" and row.get("code") == "E0100"
                        and row.get("stage") == "parse" for row in rejected)
                and any(row.get("success") is False and row.get("kind") == "compile-summary"
                        for row in rejected), "broken dependency must fail with a typed parse diagnostic")
        require(digest(executable) == rebuilt, "failed build replaced the last successful executable")
        self.cases("preserved-native", [executable], project, multiplier=2)

        deployment = self.output / "deployment"
        deployment.mkdir()
        deployed = deployment / "byte-count"
        shutil.copy2(executable, deployed)
        shutil.rmtree(project)
        require(not project.exists(), "source tree remains present during deployment check")
        self.cases("deployed", [deployed], deployment, multiplier=2, env={"PATH": ""})
        self.report["deployed_executable_sha256"] = digest(deployed)
        require(digest(deployed) == rebuilt, "deployed executable changed")


def verify(args):
    output = args.output.resolve()
    require(not output.exists() and not args.output.is_symlink(), "output directory must be new")
    require(output != ROOT and ROOT not in output.parents, "output must be outside the repository")
    compilers = [path.resolve(strict=True) for path in args.compilers]
    require(len(compilers) == len(set(compilers)), "compiler paths must be distinct")
    require(all(path.is_file() and os.access(path, os.X_OK) for path in compilers), "compiler must be executable")
    output.mkdir(parents=True)
    sources = {path.relative_to(APPLICATION).as_posix(): digest(path)
               for path in sorted(APPLICATION.rglob("*"))
               if path.is_file() and ".oxid" not in path.parts and path.name != "oxid.lock"}
    report = {"schema": "oxid-typed-package-application-v1", "status": "running",
              "scope": "byte-count project and deployment", "native": args.native,
              "source_sha256": sources, "controller_sha256": digest(Path(__file__)),
              "cases_per_execution": len(CASES), "compilers": []}
    try:
        for index, compiler in enumerate(compilers):
            directory = output / f"compiler-{index}"
            directory.mkdir()
            row = {"path": str(compiler), "sha256": digest(compiler), "status": "running"}
            report["compilers"].append(row)
            Runner(directory, compiler, row).check(args.native)
            require(digest(compiler) == row["sha256"], "compiler changed during verification")
            row["status"] = "passed"
        require(all(digest(APPLICATION / name) == sha for name, sha in sources.items()),
                "application sources changed during verification")
        report["status"] = "passed"
        print(json.dumps({"status": "passed", "compilers": len(compilers), "native": args.native,
                          "cases_per_execution": len(CASES), "output": str(output)}))
        return 0
    except (OSError, ValueError, subprocess.TimeoutExpired) as error:
        report.update(status="failed", error=str(error))
        print(str(error), file=sys.stderr)
        return 1
    finally:
        save(output / "result.json", report)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("compilers", nargs="+", type=Path)
    parser.add_argument("--output", type=Path, required=True)
    parser.add_argument("--native", action="store_true")
    args = parser.parse_args()
    try:
        return verify(args)
    except (OSError, ValueError) as error:
        print(str(error), file=sys.stderr)
        return 1


if __name__ == "__main__":
    raise SystemExit(main())
