#!/usr/bin/env python3
"""Exercise the typed language corpus through project checks, runs and native builds."""
from __future__ import annotations

import argparse
import hashlib
import json
import os
from pathlib import Path
import platform
import re
import shutil
import subprocess
import tempfile

ROOT = Path(__file__).resolve().parents[1]
SPEC = ROOT / "spec/typed-preview.md"
CORPUS = ROOT / "spec/typed-conformance.json"
MANIFEST = """[project]
name = "trial"
version = "0.1.0"
edition = "typed-preview"
entry = "src/main.ox"

[build]
entry-mode = "result"
reproducible = true

[execution]
policy = "hosted"
"""
PROCESS_MANIFEST = MANIFEST.replace('entry-mode = "result"', 'entry-mode = "process"')
OUTCOMES = ("value", "runtime", "reject", "process")


def require(ok, message):
    if not ok:
        raise ValueError(message)


def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def diagnostic_source(case):
    name = case.get("at_file", "main.ox")
    require(name in ("main.ox", "helper.ox"), "unexpected diagnostic file")
    require(name != "helper.ox" or "helper" in case, "missing diagnostic source")
    return name, case["source" if name == "main.ox" else "helper"]


def position(case):
    _, source = diagnostic_source(case)
    token = case["at"]
    require(isinstance(token, str) and token and source.count(token) == 1,
            f"{case['name']}: expected one occurrence of the diagnostic site")
    before = source[:source.index(token)]
    return before.count("\n") + 1, len(before.rsplit("\n", 1)[-1]) + 1


def validate_process(name, data):
    require(isinstance(data, dict) and data.keys() == {"args", "stdin_hex", "stdout_hex", "exit"},
            f"{name}: missing or unknown process fields")
    require(type(data["exit"]) is int and 0 <= data["exit"] <= 255, f"{name}: invalid exit status")
    args = data["args"]
    require(isinstance(args, list) and len(args) <= 16
            and all(isinstance(arg, str) and "\x00" not in arg and len(arg.encode()) <= 256 for arg in args),
            f"{name}: invalid program arguments")
    for field in ("stdin_hex", "stdout_hex"):
        text = data[field]
        require(isinstance(text, str) and len(text) <= 8192 and re.fullmatch(r"(?:[0-9a-f]{2})*", text),
                f"{name}: expected up to 4096 bytes as lowercase hex in {field}")


def load_cases(path=CORPUS):
    document = json.loads(path.read_bytes())
    require(document.keys() == {"edition", "cases"} and document["edition"] == "typed-preview",
            "expected a typed-preview corpus")
    sections = set(re.findall(r"^#{2,3} (.+)$", SPEC.read_text(encoding="utf-8"), re.MULTILINE))
    names = set()
    counts = dict.fromkeys(OUTCOMES, 0)
    for row in document["cases"]:
        name = row["name"]
        require(re.fullmatch("[a-z][a-z0-9-]{0,63}", name) and name not in names,
                f"invalid or duplicate case name: {name}")
        names.add(name)
        require(row["section"] in sections, f"{name}: no matching specification section")
        outcomes = row.keys() & set(OUTCOMES)
        require(len(outcomes) == 1 and row.keys() - {"name", "source", "section", "helper", "at", "at_file"} == outcomes,
                f"{name}: expected exactly one outcome")
        key = outcomes.pop()
        counts[key] += 1
        require("source" in row, f"{name}: missing source")
        for field in ("source", "helper"):
            if field in row:
                require(isinstance(row[field], str) and row[field].strip(), f"{name}: empty {field}")
        if key == "process":
            require("at" not in row and "at_file" not in row, f"{name}: unexpected diagnostic site")
            validate_process(name, row[key])
            continue
        require(isinstance(row[key], str) and row[key].strip() and len(row[key].splitlines()) == 1,
                f"{name}: expected one result line")
        if key == "value":
            require("at" not in row and "at_file" not in row, f"{name}: unexpected diagnostic site")
        else:
            require("at" in row, f"{name}: missing diagnostic site")
            position(row)
            require(re.fullmatch(r"E[0-9]{4}", row[key]) and row[key].startswith("E06") == (key == "runtime"),
                    f"{name}: wrong error class")
    require(all(counts.values()), "missing outcome group")
    return document["cases"]


def invoke(command, cwd, env, expected, evidence):
    result = subprocess.run(command, cwd=cwd, env=env, timeout=120,
                            stdin=subprocess.DEVNULL, capture_output=True)
    stdout = result.stdout.decode("utf-8").replace("\r\n", "\n")
    stderr = result.stderr.decode("utf-8").replace("\r\n", "\n")
    evidence.update(command=list(map(str, command)), exit=result.returncode, stdout=stdout, stderr=stderr)
    require(result.returncode == expected, f"{command[0]} returned {result.returncode}, expected {expected}")
    return stdout, stderr


def check_project(compiler, project, env, case, evidence):
    invalid = "reject" in case
    text, errors = invoke([compiler, "check", "--message-format=json"], project, env, int(invalid), evidence)
    rows = [json.loads(line) for line in text.splitlines()]
    require(not errors and rows and rows[-1]["kind"] == "check-summary"
            and rows[-1]["edition"] == "typed-preview" and rows[-1]["success"] is (not invalid)
            and rows[-1]["errors"] == int(invalid) and len(rows) == int(invalid) + 1,
            "unexpected check summary")
    if invalid:
        diagnostic = rows[0]
        primary = diagnostic["primary"]
        name, source = diagnostic_source(case)
        start = len(source[:source.index(case["at"])].encode())
        require(diagnostic["kind"] == "diagnostic" and diagnostic["severity"] == "error"
                and diagnostic["code"] == case["reject"] and Path(primary["path"]).name == name
                and primary["start"] == start < primary["end"] <= len(source.encode()),
                "wrong diagnostic or source span")
        expected = position(case)
        require((primary["line"], primary["column"]) == expected, "wrong diagnostic location")
        return expected
    return None


def diagnostic_location(stderr, code, case):
    require(re.findall(r"error\[(E[0-9]{4})\]", stderr) == [code], f"expected exactly {code}")
    locations = re.findall(r"(?m)^[ \t]*-->[ \t]+(.+):([0-9]+):([0-9]+)[ \t]*$", stderr)
    require(len(locations) == 1, "expected one primary source location")
    path, line, column = locations[0]
    name, _ = diagnostic_source(case)
    require(path.replace("\\", "/").rsplit("/", 1)[-1] == name, "wrong primary source file")
    return int(line), int(column)


def check_process(command, cwd, env, expected, evidence):
    # Do not decode or normalize line endings in a program's byte stream.
    argv = [*command, *expected["args"]]
    result = subprocess.run(argv, cwd=cwd, env=env, timeout=120, capture_output=True,
                            input=bytes.fromhex(expected["stdin_hex"]))
    evidence.update(command=list(map(str, argv)), exit=result.returncode,
                    stdin_hex=expected["stdin_hex"], stdout_hex=result.stdout.hex(),
                    stderr_hex=result.stderr.hex())
    require(result.returncode == expected["exit"], f"wrong process status {result.returncode}")
    require(not result.stderr and result.stdout.hex() == expected["stdout_hex"],
            "wrong process bytes or unexpected stderr")


def check_execution(command, cwd, env, case, evidence, location=None):
    if "process" in case:
        return check_process(command, cwd, env, case["process"], evidence)
    if "value" in case:
        stdout, stderr = invoke(command, cwd, env, 0, evidence)
        require(stdout == case["value"] + "\n" and not stderr, "wrong value or extra output")
        return None
    stdout, stderr = invoke(command, cwd, env, 1, evidence)
    require(not stdout, "failed execution emitted a result")
    actual = diagnostic_location(stderr, case.get("reject") or case["runtime"], case)
    require(actual == position(case) and (location is None or actual == location), "error location differs")
    return actual


def exercise(case, compiler, root, report):
    project = root / "project"
    src = project / "src"
    src.mkdir(parents=True)
    manifest = PROCESS_MANIFEST if "process" in case else MANIFEST
    (project / "oxid.toml").write_bytes(manifest.encode())
    report["entry_mode"] = "process" if "process" in case else "result"
    (src / "main.ox").write_bytes(case["source"].encode())
    if "helper" in case:
        (src / "helper.ox").write_bytes(case["helper"].encode())
    env = dict(os.environ, OXID_CACHE_DIR=str(root / "cache"))
    env.pop("OXID_PATH", None)
    location = check_project(compiler, project, env, case, report.setdefault("check", {}))
    run = [compiler, "run"]
    if "process" in case and case["process"]["args"]:
        run.append("--")
    location = check_execution(run, project, env, case,
                               report.setdefault("interpreter", {}), location)
    suffix = ".exe" if os.name == "nt" else ""
    outputs = {}
    invalid = "reject" in case
    for profile in ("dev", "release"):
        row = report.setdefault(profile, {})
        stdout, stderr = invoke([compiler, "build", "--profile", profile], project, env,
                                int(invalid), row.setdefault("build", {}))
        target = project / ".oxid/bin" / ("trial" + suffix)
        if invalid:
            require(not stdout and not os.path.lexists(target)
                    and diagnostic_location(stderr, case["reject"], case) == location,
                    f"{profile} build accepted invalid source or disagreed with check")
        else:
            require(target.is_file() and not target.is_symlink(), f"missing {profile} program")
            deployed = root / profile
            deployed.mkdir()
            binary = deployed / ("program" + suffix)
            target.rename(binary)
            row["binary_sha256"] = digest(binary)
            outputs[profile] = binary
    # Discard the entire temporary project before either program is invoked.
    shutil.rmtree(project)
    for profile, binary in outputs.items():
        check_execution([binary], binary.parent, env, case, report[profile].setdefault("run", {}), location)
    report["passed"] = True


def verify(compiler, output):
    compiler = compiler.resolve(strict=True)
    output = output.resolve()
    require(ROOT not in (output, *output.parents), "choose a new directory outside the checkout")
    cases = load_cases()
    output.mkdir(parents=True, exist_ok=False)
    report = {"status": "failed", "edition": "typed-preview", "host": platform.platform(),
              "machine": platform.machine(), "compiler_sha256": digest(compiler),
              "corpus_sha256": digest(CORPUS), "spec_sha256": digest(SPEC),
              "manifest": MANIFEST, "process_manifest": PROCESS_MANIFEST, "cases": []}
    try:
        for case in cases:
            row = {"name": case["name"], "section": case["section"], "passed": False}
            report["cases"].append(row)
            try:
                with tempfile.TemporaryDirectory(prefix="oxid-check-") as directory:
                    exercise(case, compiler, Path(directory), row)
            except (ValueError, OSError, KeyError, UnicodeError, subprocess.TimeoutExpired) as error:
                row["error"] = str(error)
                print(f"{case['name']} failed: {error}", flush=True)
        require(digest(compiler) == report["compiler_sha256"] and digest(CORPUS) == report["corpus_sha256"]
                and digest(SPEC) == report["spec_sha256"], "inputs changed during verification")
        require(all(row["passed"] for row in report["cases"]), "language conformance checks failed")
        report["status"] = "passed"
    finally:
        (output / "result.json").write_text(json.dumps(report, indent=2) + "\n", encoding="utf-8")
    print(f"Passed {len(cases)} cases across {len({c['section'] for c in cases})} specification sections")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("compiler", type=Path)
    parser.add_argument("--output", type=Path, required=True)
    args = parser.parse_args()
    verify(args.compiler, args.output)
