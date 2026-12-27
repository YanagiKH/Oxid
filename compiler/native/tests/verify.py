#!/usr/bin/env python3
"""Run actual scalar-compiler, Clang, differential and deployment acceptance.

The reference compiler is an offline oracle. An optional two-generation
rebuild runs the Oxid compiler and LLVM tools separately.
"""
from __future__ import annotations

import argparse
import hashlib
import importlib.util
import json
import os
from pathlib import Path
import re
import selectors
import shutil
import signal
import subprocess
import sys
import tarfile
import tempfile
import time

ROOT = Path(__file__).resolve().parents[1]
SPEC = importlib.util.spec_from_file_location("scalar_build", ROOT / "build.py")
driver = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(driver)
PACKAGE_SPEC = importlib.util.spec_from_file_location("scalar_package", ROOT / "package.py")
packager = importlib.util.module_from_spec(PACKAGE_SPEC)
PACKAGE_SPEC.loader.exec_module(packager)
INPUT_SPEC = importlib.util.spec_from_file_location(
    "scalar_compiler_fixture_data", ROOT.parents[1] / "scripts/verify_native_compiler_fixture_data.py")
fixture_data = importlib.util.module_from_spec(INPUT_SPEC)
INPUT_SPEC.loader.exec_module(fixture_data)


def require(condition: bool, message: str) -> None:
    if not condition:
        raise RuntimeError(message)


def record(directory: Path, name: str, command: list[str], result) -> dict:
    (directory / (name + ".stdout")).write_bytes(result.stdout)
    (directory / (name + ".stderr")).write_bytes(result.stderr)
    row = {"command": command, "status": result.returncode,
           "stdout_sha256": hashlib.sha256(result.stdout).hexdigest(),
           "stderr_sha256": hashlib.sha256(result.stderr).hexdigest()}
    (directory / (name + ".json")).write_text(json.dumps(row, indent=2) + "\n")
    return row


def run(command: list[str], cwd: Path, timeout: int, clear_environment: bool = True):
    return subprocess.run(command, cwd=cwd, stdin=subprocess.DEVNULL,
                          stdout=subprocess.PIPE, stderr=subprocess.PIPE,
                          timeout=timeout, check=False,
                          env={} if clear_environment else None)


SOURCE_ERROR = b": error: invalid or unsupported Oxid source\n"
INPUT_ERROR = b"error: could not read Oxid source\n"
RESOURCE_ERROR = b"error: compiler resource limit exceeded\n"
SOURCE_BYTE_LIMIT = 2 * 1024 * 1024
SOURCE_TOKEN_LIMIT = 524288
FUNCTION_LIMIT = 1024


def check_source_rejection(name, result, source: Path | None = None):
    path = re.escape(os.fsencode(source)) if source is not None else rb"[^\r\n]+"
    pattern = path + rb":[1-9][0-9]*:[1-9][0-9]*" + re.escape(SOURCE_ERROR)
    require(result.returncode == 65 and result.stdout == b"" and re.fullmatch(pattern, result.stderr),
            name + ": rejected source needs one location diagnostic and no LLVM")


# Emitted native bytes come from emit.ox; reference tuples come from the
# existing frontend/oir/mod.rs runtime diagnostic contract, not source paths.
RUNTIME_EXPECTATIONS = {
    "overflow": (b"integer overflow\n", "E0604", "checked i32 arithmetic overflow"),
    "division by zero": (b"division by zero\n", "E0607", "checked i32 division by zero"),
    "byte overflow": (b"integer overflow\n", "E0604", "checked u8 arithmetic overflow"),
    "byte division by zero": (b"division by zero\n", "E0607", "checked u8 division by zero"),
    "byte conversion": (b"byte conversion out of range\n", "E0610",
                        "checked i32 to u8 conversion out of range"),
    "i64 overflow": (b"integer overflow\n", "E0604", "checked i64 arithmetic overflow"),
    "i64 division by zero": (b"division by zero\n", "E0607", "checked i64 division by zero"),
    "i64 int conversion": (b"i32 conversion out of range\n", "E0610",
                           "checked i64 to i32 conversion out of range"),
    "i64 byte conversion": (b"byte conversion out of range\n", "E0610",
                            "checked i64 to u8 conversion out of range"),
    "array index": (b"array index out of bounds\n", "E0606", "array index out of bounds"),
    "shift count": (b"integer shift count must be nonnegative and below the bit width\n",
                    "E0611", "integer shift count must be nonnegative and below the bit width"),
    "i8 overflow": (b"integer overflow\n", "E0604", "checked i8 arithmetic overflow"),
    "i8 division by zero": (b"division by zero\n", "E0607", "checked i8 division by zero"),
    "i16 overflow": (b"integer overflow\n", "E0604", "checked i16 arithmetic overflow"),
    "i16 division by zero": (b"division by zero\n", "E0607", "checked i16 division by zero"),
    "u16 overflow": (b"integer overflow\n", "E0604", "checked u16 arithmetic overflow"),
    "u16 division by zero": (b"division by zero\n", "E0607", "checked u16 division by zero"),
    "i16 to u64": (b"u64 conversion out of range\n", "E0610",
                   "checked i16 to u64 conversion out of range"),
    "i32 to i16": (b"i16 conversion out of range\n", "E0610",
                   "checked i32 to i16 conversion out of range"),
    "i32 to i8": (b"i8 conversion out of range\n", "E0610",
                  "checked i32 to i8 conversion out of range"),
    "i32 to u16": (b"u16 conversion out of range\n", "E0610",
                   "checked i32 to u16 conversion out of range"),
    "i8 to u64": (b"u64 conversion out of range\n", "E0610",
                  "checked i8 to u64 conversion out of range"),
    "u16 to u8": (b"byte conversion out of range\n", "E0610",
                  "checked u16 to u8 conversion out of range"),
    "u64 to i16": (b"i16 conversion out of range\n", "E0610",
                   "checked u64 to i16 conversion out of range"),
    "u64 to i8": (b"i8 conversion out of range\n", "E0610",
                  "checked u64 to i8 conversion out of range"),
    "u64 to u16": (b"u16 conversion out of range\n", "E0610",
                   "checked u64 to u16 conversion out of range"),
    "u64 overflow": (b"integer overflow\n", "E0604", "checked u64 arithmetic overflow"),
    "u64 division by zero": (b"division by zero\n", "E0607", "checked u64 division by zero"),
    "i32 to u64": (b"u64 conversion out of range\n", "E0610",
                   "checked i32 to u64 conversion out of range"),
    "i64 to u64": (b"u64 conversion out of range\n", "E0610",
                   "checked i64 to u64 conversion out of range"),
    "u64 to i32": (b"i32 conversion out of range\n", "E0610",
                   "checked u64 to i32 conversion out of range"),
    "u64 to i64": (b"i64 conversion out of range\n", "E0610",
                   "checked u64 to i64 conversion out of range"),
    "u64 to u8": (b"byte conversion out of range\n", "E0610",
                  "checked u64 to u8 conversion out of range"),
    "u64 to u32": (b"u32 conversion out of range\n", "E0610",
                   "checked u64 to u32 conversion out of range"),
    "u32 overflow": (b"integer overflow\n", "E0604", "checked u32 arithmetic overflow"),
    "u32 division by zero": (b"division by zero\n", "E0607", "checked u32 division by zero"),
    "i32 to u32": (b"u32 conversion out of range\n", "E0610",
                   "checked i32 to u32 conversion out of range"),
    "i64 to u32": (b"u32 conversion out of range\n", "E0610",
                   "checked i64 to u32 conversion out of range"),
    "u32 to i32": (b"i32 conversion out of range\n", "E0610",
                   "checked u32 to i32 conversion out of range"),
    "u32 to u8": (b"byte conversion out of range\n", "E0610",
                  "checked u32 to u8 conversion out of range"),
    "character conversion": (b"integer is outside the Unicode scalar range\n", "E0612",
                             "integer is outside the Unicode scalar range"),
}
NATIVE_DEPTH_ERROR = b"call depth limit exceeded\n"


def runtime_expectation(case: dict):
    family = case.get("error")
    require(type(family) is str and family in RUNTIME_EXPECTATIONS,
            case["name"] + ": unknown checked runtime failure family")
    return RUNTIME_EXPECTATIONS[family]


def check_native_behavior(case: dict, result) -> None:
    if case["kind"] == "value":
        require(result.returncode == 0 and result.stderr == b""
                and result.stdout == case["stdout"].encode(), case["name"] + ": wrong value")
    elif case["kind"] == "runtime":
        if case.get("error") == "call depth limit":
            expected = NATIVE_DEPTH_ERROR
        else:
            expected, _, _ = runtime_expectation(case)
        require(result.returncode == 1 and result.stdout == b""
                and result.stderr == expected,
                case["name"] + ": wrong checked runtime failure")
    else:
        require(False, case["name"] + ": no native executable is expected for this case")


def unique_reference_object(pairs):
    require(len({key for key, _ in pairs}) == len(pairs), "duplicate reference diagnostic field")
    return dict(pairs)


def reference_runtime_records(result):
    require(result.returncode == 1 and result.stderr == b"",
            "reference runtime failure requires status1 and a clean JSON channel")
    lines = result.stdout.split(b"\n")
    require(len(lines) == 3 and lines[-1] == b""
            and all(line.startswith(b"{") and line.endswith(b"}") for line in lines[:2])
            and all(byte >= 32 for line in lines[:2] for byte in line),
            "reference runtime failure requires exactly two complete JSON records")
    try:
        return [json.loads(line.decode("utf-8"), object_pairs_hook=unique_reference_object)
                for line in lines[:2]]
    except (ValueError, UnicodeError) as error:
        raise RuntimeError("invalid reference runtime diagnostic JSON") from error


def reference_primary(value) -> bool:
    if type(value) is not dict or set(value) != {
        "file_id", "path", "start", "end", "line", "column", "end_line", "end_column",
    }:
        return False
    integers = ("file_id", "start", "end", "line", "column", "end_line", "end_column")
    return (all(type(value[key]) is int for key in integers)
            and value["file_id"] >= 0 and 0 <= value["start"] <= value["end"]
            and 1 <= value["line"] <= value["end_line"]
            and value["column"] >= 1 and value["end_column"] >= 1
            and (value["line"] != value["end_line"] or value["column"] <= value["end_column"])
            and type(value["path"]) is str and bool(value["path"])
            and not any(ord(char) < 32 or 127 <= ord(char) < 160 for char in value["path"]))


def check_reference_behavior(case: dict, result) -> None:
    if case["kind"] == "value":
        check_native_behavior(case, result)
    elif case["kind"] == "runtime":
        _, code, message = runtime_expectation(case)
        stage = "oir-owned-run" if case["error"] == "array index" else "oir-run"
        diagnostic, summary = reference_runtime_records(result)
        require(type(diagnostic) is dict and set(diagnostic) == {
            "schema_version", "edition", "kind", "severity", "code", "stage", "message",
            "primary", "secondary", "notes",
        } and type(diagnostic["schema_version"]) is int and diagnostic["schema_version"] == 1
                and diagnostic["edition"] == "typed-preview" and diagnostic["kind"] == "diagnostic"
                and diagnostic["severity"] == "error" and diagnostic["code"] == code
                and diagnostic["stage"] == stage and diagnostic["message"] == message
                and reference_primary(diagnostic["primary"])
                and diagnostic["secondary"] == [] and diagnostic["notes"] == [],
                case["name"] + ": wrong reference runtime diagnostic code, stage or family")
        require(type(summary) is dict and set(summary) == {
            "schema_version", "edition", "kind", "success", "errors", "result",
        } and type(summary["schema_version"]) is int and summary["schema_version"] == 1
                and summary["edition"] == "typed-preview" and summary["kind"] == "run-summary"
                and summary["success"] is False and type(summary["errors"]) is int
                and summary["errors"] == 1 and summary["result"] is None,
                case["name"] + ": wrong reference failed-run summary")
    else:
        require(case["kind"] == "reject" and result.returncode != 0,
                case["name"] + ": reference accepted invalid source")


def source_for(case: dict) -> bytes:
    if "file" in case:
        return (ROOT / "tests/fixtures" / case["file"]).read_bytes()
    return case["source"].encode()


def actual_protocol(compiler: Path, clang: Path, runtime: Path,
                    output: Path, timeout: int) -> list[dict]:
    target = driver.host_target()
    evidence = output / "actual-protocol"
    evidence.mkdir()
    source = evidence / "valid.ox"
    source.write_text("fn main()->i32{return 42;}\n")
    sentinel = evidence / "existing"
    sentinel.write_bytes(b"original\x00bytes\n")
    original = sentinel.stat()
    try:
        driver.build(compiler, source, clang, runtime, sentinel, "dev", timeout)
    except driver.BuildError as error:
        require("already exists" in str(error), "existing output failed for an unrelated reason")
    else:
        raise RuntimeError("build replaced an existing output")
    require(sentinel.read_bytes() == b"original\x00bytes\n"
            and sentinel.stat().st_ino == original.st_ino,
            "existing output bytes/inode changed")

    rows = []
    for selected in driver.TARGETS.values():
        command = [str(compiler), str(source), f"--target={selected}"]
        result = run(command, evidence, timeout)
        driver.module_from_result(result, selected)
        rows.append(record(evidence, selected, command, result))
    command = [str(compiler), str(source), "--target=unknown"]
    result = run(command, evidence, timeout)
    require(result.returncode == 64 and result.stdout == b"" and result.stderr.startswith(b"usage: "),
            "unsupported targets must fail before writing LLVM")
    rows.append(record(evidence, "invalid-target", command, result))

    missing = evidence / "absent.ox"
    missing_command = driver.compiler_command(compiler, missing, target)
    absent = run(missing_command, evidence, timeout)
    require((absent.returncode, absent.stdout, absent.stderr) == (66, b"", INPUT_ERROR),
            "missing input must report its error without LLVM")
    rows.append(record(evidence, "missing-input", missing_command, absent))

    # This uses the real compiler and real Clang, but an invalid C runtime input
    # deliberately forces linking/compilation failure after accepted LLVM.
    broken_runtime = evidence / "invalid-runtime.c"
    broken_runtime.write_text("this is not a C translation unit\n")
    failed_destination = evidence / "clang-failure-output"
    try:
        driver.build(compiler, source, clang, broken_runtime, failed_destination,
                     "release", timeout, evidence / "clang-failure")
    except driver.BuildError as error:
        require("Clang rejected" in str(error), "Clang failure control did not reach Clang")
    else:
        raise RuntimeError("invalid runtime unexpectedly linked")
    require(not os.path.lexists(failed_destination), "Clang failure published output")

    # Process entry mode installs SIGPIPE handling before source delivery. A
    # real failed stdout write must return74 rather than print a main result,
    # report success, or terminate with SIGPIPE.
    reader, writer = os.pipe()
    os.close(reader)
    command = driver.compiler_command(compiler, source, target)
    try:
        child = subprocess.Popen(command, cwd=evidence, stdin=subprocess.DEVNULL,
                                 stdout=writer, stderr=subprocess.PIPE, env={})
    finally:
        os.close(writer)
    _, stderr = child.communicate(timeout=timeout)
    require(child.returncode == 74 and stderr == b"", "closed stdout did not return process status74")
    pipe_result = subprocess.CompletedProcess(command, child.returncode, b"", stderr)
    rows.append(record(evidence, "closed-stdout", command, pipe_result))

    maximum = evidence / "maximum-source.ox"
    maximum.write_bytes(b"fn main()->i32{return 42;}\n".ljust(SOURCE_BYTE_LIMIT, b" "))
    maximum_command = driver.compiler_command(compiler, maximum, target)
    maximum_result = run(maximum_command, evidence, timeout)
    driver.module_from_result(maximum_result, target)
    rows.append(record(evidence, "maximum-source", maximum_command, maximum_result))

    too_large = evidence / "too-large.ox"
    too_large.write_bytes(b" " * (SOURCE_BYTE_LIMIT + 1))
    large_command = driver.compiler_command(compiler, too_large, target)
    large_result = run(large_command, evidence, timeout)
    require((large_result.returncode, large_result.stdout, large_result.stderr) == (68, b"", RESOURCE_ERROR),
            "input byte limit was not enforced")
    rows.append(record(evidence, "input-limit", large_command, large_result))

    function_source = evidence / "function-limit.ox"
    functions = "fn main()->i32{return 42;}\n" + "".join(
        f"fn f{index}()->i32{{return {index};}}\n" for index in range(FUNCTION_LIMIT - 1)
    )
    function_source.write_text(functions, encoding="ascii")
    function_command = driver.compiler_command(compiler, function_source, target)
    admitted = run(function_command, evidence, timeout)
    driver.module_from_result(admitted, target)
    rows.append(record(evidence, "maximum-functions", function_command, admitted))
    function_source.write_text(functions + "fn extra()->i32{return 0;}\n", encoding="ascii")
    refused = run(function_command, evidence, timeout)
    require((refused.returncode, refused.stdout, refused.stderr) == (68, b"", RESOURCE_ERROR),
            "function count limit was not enforced")
    rows.append(record(evidence, "function-limit", function_command, refused))

    # The function, return statement and EOF take twelve tokens. Empty
    # sibling blocks add two each without increasing the nesting depth.
    tokens = evidence / "token-limit.ox"
    prefix = b"fn main()->i32{" + b"{}" * ((SOURCE_TOKEN_LIMIT - 12) // 2)
    tokens.write_bytes(prefix + b"return 42;}")
    token_command = driver.compiler_command(compiler, tokens, target)
    admitted = run(token_command, evidence, timeout)
    driver.module_from_result(admitted, target)
    rows.append(record(evidence, "maximum-tokens", token_command, admitted))
    tokens.write_bytes(prefix + b"return -42;}")
    token_result = run(token_command, evidence, timeout)
    require((token_result.returncode, token_result.stdout, token_result.stderr) == (68, b"", RESOURCE_ERROR),
            "token count limit was not enforced")
    rows.append(record(evidence, "token-limit", token_command, token_result))

    # Large decimal exponents can cancel leading zeros. Truncating the
    # exponent to seven digits would also admit the overflowing case.
    decimals = evidence / "long-decimal.ox"
    decimal_command = driver.compiler_command(compiler, decimals, target)
    decimals.write_bytes(b"fn main()->f64{return 0." + b"0" * 2_000_000 + b"1e2000001;}")
    admitted = run(decimal_command, evidence, timeout)
    module = driver.module_from_result(admitted, target)
    require(b"4607182418800017408" in module, "long decimal must round to 1.0")
    rows.append(record(evidence, "long-decimal", decimal_command, admitted))
    decimals.write_bytes(b"fn main()->f64{return 0." + b"0" * 1_000_000 + b"1e10000010;}")
    overflow = run(decimal_command, evidence, timeout)
    check_source_rejection("long-decimal-overflow", overflow, decimals)
    rows.append(record(evidence, "long-decimal-overflow", decimal_command, overflow))

    nested = evidence / "nested"
    nested.mkdir()
    nested_entry = nested / "main.ox"
    nested_entry.write_text("mod outer;fn main()->i32{return 42;}\n")
    (nested / "outer.ox").write_text("mod inner;\n")
    (nested / "outer").mkdir()
    inner = nested / "outer/inner.ox"
    command = driver.compiler_command(compiler, nested_entry, target)
    for name, code, position in (
        ("nested-lexical-error", "// 雪\r\n  @\n", b"2:3"),
        ("nested-type-error", "fn read()->i32{\n  return true;\n}\n", b"2:10"),
        ("nested-source-eof", "fn read()->i32{\n  return 1;\n", b"3:1"),
    ):
        inner.write_text(code, encoding="utf-8")
        outcome = run(command, nested, timeout)
        check_source_rejection(name, outcome, inner)
        expected = os.fsencode(inner) + b":" + position + SOURCE_ERROR
        require(outcome.stderr == expected, name + ": incorrect module-relative position")
        rows.append(record(evidence, name, command, outcome))

    destination = nested / "rejected"
    try:
        driver.build(compiler, nested_entry, clang, runtime, destination, "dev", timeout)
    except driver.BuildError as error:
        require(f"{inner}:3:1" in str(error), "the build driver hid the compiler location")
    else:
        raise RuntimeError("rejected nested source was linked")
    require(not destination.exists(), "rejected nested source was published")

    reader, writer = os.pipe()
    os.close(reader)
    try:
        child = subprocess.Popen(command, cwd=nested, stdin=subprocess.DEVNULL,
                                 stdout=subprocess.PIPE, stderr=writer, env={})
    finally:
        os.close(writer)
    stdout, _ = child.communicate(timeout=timeout)
    require((child.returncode, stdout) == (65, b""), "closed stderr masked the source error")
    rows.append(record(evidence, "closed-stderr", command,
                       subprocess.CompletedProcess(command, child.returncode, stdout, b"")))

    # Keep each recursive call non-tail so -O0 retains all admitted frames.
    # One i32 parameter plus 4095 scalar locals fills the scalar slot budget.
    frame_cases = []
    for ty, suffix, prefix in (("i32", "", "full-frames"), ("i64", "i64", "full-i64-frames")):
        locals_source = "".join(f"let v{index}=0{suffix};" for index in range(4095))
        descend = (f"fn descend(n:i32)->{ty}{{" + locals_source
                   + f"if n==0{{return v4094;}}return 1{suffix}+descend(n-1);}}")
        frame_cases.append((ty, prefix, descend, f"descend(126)-84{suffix}"))
    # One parameter, 31 1024-byte arrays and one 1016-byte array use 4096 cells.
    arrays = "".join(f'let v{index}=b"' + "*" + "A" * (length - 1) + '";'
                     for index, length in enumerate([1024] * 31 + [1016]))
    byte_frames = ("fn descend(n:i32)->u8{" + arrays
                   + "if n==0{return v31[0];}return 1u8+descend(n-1);}")
    frame_cases.append(("u8", "full-byte-array-frames", byte_frames, "descend(126)-126u8"))
    record_fields = ",".join(f"x{index}:i64" for index in range(64))
    record_values = ",".join(f"x{index}:42i64" for index in range(64))
    record_frame = (f"#[derive(Copy)]struct Row{{{record_fields}}}"
                    f"fn main()->i64{{let original=Row{{{record_values}}};"
                    + "".join(f"let copy{index}=original;" for index in range(63)))
    for ty, prefix, descend, admitted in frame_cases:
        for name, entry, expected in (
            (prefix, admitted, (0, b"42\n", b"")),
            (prefix + "-refused", "descend(127)", (1, b"", NATIVE_DEPTH_ERROR)),
        ):
            source = evidence / f"{name}.ox"
            source.write_text(descend + f"fn main()->{ty}{{return {entry};}}\n", encoding="ascii")
            receipts = []
            for profile in ("dev", "release"):
                binary = evidence / f"{name}-{profile}"
                receipts.append(driver.build(compiler, source, clang, runtime, binary,
                                             profile, timeout, evidence / f"{name}-{profile}-build"))
            source.rename(evidence / f"{name}.retained")
            for receipt in receipts:
                command = [receipt["output"]]
                result = run(command, evidence, timeout)
                row = record(evidence, f'{name}-{receipt["profile"]}', command, result)
                rows.append({**row, "build": receipt})
                require((result.returncode, result.stdout, result.stderr) == expected,
                        f'{name}: wrong result at {receipt["profile"]}, '
                        f'exit={result.returncode}, stderr={result.stderr[:256]!r}')
    source = evidence / "full-record-frame.ox"
    source.write_text(record_frame + "return copy62.x63;}", encoding="ascii")
    receipts = []
    for profile in ("dev", "release"):
        binary = evidence / f"full-record-frame-{profile}"
        receipts.append(driver.build(compiler, source, clang, runtime, binary,
                                     profile, timeout, evidence / f"full-record-frame-{profile}-build"))
    source.rename(evidence / "full-record-frame.retained")
    for receipt in receipts:
        command = [receipt["output"]]
        result = run(command, evidence, timeout)
        row = record(evidence, f'full-record-frame-{receipt["profile"]}', command, result)
        rows.append({**row, "build": receipt})
        require((result.returncode, result.stdout, result.stderr) == (0, b"42\n", b""),
                "full record frame did not preserve the final field")
    # Each full i64 array uses 1024 eight-byte cells, including the parameter.
    # A fifth binding exceeds the function's 4096-cell budget even when no
    # element of that binding would be used.
    wide_frame = ("fn at_limit(value:[i64;1024])->i64{"
                  "let first=value;let second=first;let third=second;")
    source = evidence / "full-wide-array-frame.ox"
    values = "0i64," * 1023 + "42i64"
    entry = f"fn main()->i64{{return at_limit([{values}]);}}"
    source.write_text(wide_frame + "return third[1023];}" + entry, encoding="ascii")
    receipts = []
    for profile in ("dev", "release"):
        name = f"full-wide-array-frame-{profile}"
        receipts.append(driver.build(compiler, source, clang, runtime, evidence / name,
                                     profile, timeout, evidence / (name + "-build")))
    source.rename(evidence / "full-wide-array-frame.retained")
    for receipt in receipts:
        command = [receipt["output"]]
        result = run(command, evidence, timeout)
        name = f'full-wide-array-frame-{receipt["profile"]}'
        row = record(evidence, name, command, result)
        rows.append({**row, "build": receipt})
        require((result.returncode, result.stdout, result.stderr) == (0, b"42\n", b""),
                "full i64 array frame did not preserve its last element")
    for name, code in (
        ("wide-array-frame-limit", wide_frame + "let extra=third;return 0i64;}"
         + "fn main()->i32{return 42;}"),
        ("enum-variant-limit", "enum Choice{" + ",".join(f"V{i}" for i in range(65))
         + "}fn main()->i32{return 42;}"),
        ("enum-storage-limit", "enum Choice{" + ",".join(f"V{i}([i64;1024])" for i in range(4))
         + "}fn main()->i32{return 42;}"),
        ("record-array-storage-limit",
         "struct Wide{a:[i64;1024],b:[i64;1024],c:[i64;1024],d:[i64;1024],extra:bool}"
         "fn unsupported(a:Wide)->i32{return 0;}fn main()->i32{return 42;}"),
        ("wide-array-length-limit", "fn unsupported(a:[i64;1025])->i32{return 0;}"
         "fn main()->i32{return 42;}"),
        ("byte-array-frame-limit", byte_frames.replace("if n==0", "let extra=0;if n==0")
         + "fn main()->u8{return descend(0);}"),
        ("byte-literal-limit", 'fn main()->i32{let bytes=b"' + 'A' * 1025 + '";return 0;}'),
        ("byte-list-limit", 'fn main()->i32{let bytes=[' + '0u8,' * 1025 + '];return 0;}'),
        ("record-field-limit", f"#[derive(Copy)]struct Row{{{record_fields},extra:i32}}"
         "fn main()->i32{return 42;}"),
        ("record-frame-limit", record_frame + "let extra=original;return extra.x63;}"),
    ):
        source = evidence / (name + ".ox")
        source.write_text(code, encoding="ascii")
        command = driver.compiler_command(compiler, source, target)
        outcome = run(command, evidence, timeout)
        require((outcome.returncode, outcome.stdout, outcome.stderr) == (68, b"", RESOURCE_ERROR),
                name + ": oversized input did not fail before emitting LLVM")
        rows.append(record(evidence, name, command, outcome))
    for name, malformed in (
            ("utf8-overlong", b"\xc0\xaf"),
            ("utf8-surrogate", b"\xed\xa0\x80"),
            ("utf8-truncated", b"\xf0\x9f\xa6")):
        source = evidence / (name + ".ox")
        source.write_bytes(b"fn main()->i32{return 42;}\n// " + malformed)
        command = driver.compiler_command(compiler, source, target)
        outcome = run(command, evidence, timeout)
        check_source_rejection(name, outcome, source)
        require(outcome.stderr == os.fsencode(source) + b":2:4" + SOURCE_ERROR,
                name + ": malformed UTF-8 was reported at the wrong position")
        rows.append(record(evidence, name, command, outcome))
    return rows


def verify_large_project(compiler: Path, clang: Path, runtime: Path, output: Path, timeout: int) -> dict:
    """Build the same multi-file rate table with and without optimization."""
    evidence = output / "large-project"
    project = evidence / "rates"
    src = project / "src"
    src.mkdir(parents=True)
    (project / "oxid.toml").write_text(
        '[project]\nname="rates"\nversion="0.1.0"\nedition="typed-preview"\nentry="src/main.ox"\n'
        '[build]\nentry-mode="process"\n[execution]\npolicy="hosted"\n', encoding="ascii")
    zones, routes, weights = 88, 10, 38
    entry = [f"mod zone_{z};" for z in range(zones)]
    entry.extend(["fn main() -> i32 {", "    let mut total = 0;"])
    expected = 0
    for z in range(zones):
        module = []
        for r in range(routes):
            module.append(f"fn rate_{r}(weight: i32) -> i32 {{")
            for w in range(weights):
                fee = z * (r + 1) + 3 * w + 7
                module.extend([f"    if weight <= {w} {{", f"        return {fee}+weight;", "    }"])
            module.extend(["    return 0;", "}"])
        module.extend(["pub fn quote(weight: i32) -> i32 {", "    let mut sum = 0;"])
        module.extend(f"    sum = sum + rate_{r}(weight);" for r in range(routes))
        module.extend(["    return sum;", "}"])
        (src / f"zone_{z}.ox").write_text("\n".join(module) + "\n", encoding="ascii")
        weight = z % weights
        entry.append(f"    total = total + crate::zone_{z}::quote({weight});")
        expected += z * routes * (routes + 1) // 2 + routes * (4 * weight + 7)
    entry.extend([f"    if total == {expected} {{ return 42; }}", "    return 1;", "}"])
    (src / "main.ox").write_text("\n".join(entry) + "\n", encoding="ascii")
    sources = [path.read_bytes() for path in src.glob("*.ox")]
    lines = sum(data.count(b"\n") for data in sources)
    size = sum(map(len, sources))
    require(len(sources) == 89 and lines > 100_000 and 1024 * 1024 < size <= SOURCE_BYTE_LIMIT,
            "large rate table did not exercise the advertised project size")
    receipts = []
    for profile in ("dev", "release"):
        receipts.append(driver.build_project(compiler, project, clang, runtime, evidence / profile,
                                              profile, timeout))
    require(receipts[0]["module_sha256"] == receipts[1]["module_sha256"]
            and receipts[0]["inputs"] == receipts[1]["inputs"],
            "rate table inputs or generated LLVM differed by profile")
    project.rename(evidence / "retained")
    for receipt in receipts:
        command = [receipt["output"]]
        result = run(command, evidence, timeout)
        receipt["run"] = record(evidence, receipt["profile"], command, result)
        require((result.returncode, result.stdout, result.stderr) == (42, b"", b""),
                "compiled rate table gave an incorrect total")
    return {"modules": len(sources), "lines": lines, "bytes": size, "expected_total": expected,
            "functions": 1 + zones * (routes + 1), "profiles": receipts}


def verify_modules(compiler: Path, clang: Path, runtime: Path, reference: Path,
                   output: Path, timeout: int) -> list[dict]:
    target = driver.host_target()
    evidence = output / "modules"
    evidence.mkdir()
    cases = (
        ("else-if-chain", 0, True, {
            "main.ox": "mod score;fn main()->i32{return crate::score::value(2);}",
            "score.ox": "fn skipped()->bool{let zero=0;return 1/zero==0;}"
                        "pub fn value(n:i32)->i32{if n==1{return 0;}else if n==2{return 42;}"
                        "else if skipped(){return 1;}else{return 2;}}",
        }),
        ("primitive-value-names", 0, True, {
            "main.ox": "struct Point{f64:f32}fn f32()->i32{return 40;}"
                       "fn i16(i32:i32)->i32{return i32;}"
                       "fn main()->i32{let f64=2;let p=Point{f64:f32::from_bits(1065353216u32)};"
                       "if p.f64==1f32{return f32()+i16(f64);}return 0;}",
        }),
        ("primitive-type-redeclaration", 65, True, {
            "main.ox": "struct f32{value:i32}fn main()->i32{return 42;}",
        }),
        ("primitive-type-alias", 65, True, {
            "main.ox": "mod data;use crate::data::Point as f64;fn main()->i32{return 42;}",
            "data.ox": "pub struct Point{x:i32}",
        }),
        ("qualified-float-call", 0, True, {
            "main.ox": "mod math;fn value()->i32{return 25;}"
                       "fn main()->i32{if crate::math::square().sqrt().to_f64()==5.0{return 42;}return 0;}",
            "math.ox": "pub fn square()->f32{return crate::value().to_f32();}",
        }),
        ("qualified-float-only", 65, True, {
            "main.ox": "mod math;fn main()->i64{return crate::math::value().to_i64();}",
            "math.ox": "pub fn value()->i32{return 42;}",
        }),
        ("sibling-modules", 0, True, {
            "main.ox": "mod a;fn base()->i32{return 40;}mod b;"
                       "fn main()->i32{return crate::a::value()+crate::b::value();}",
            "a.ox": "pub fn value()->i32{return crate::base()+local();}fn local()->i32{return 1;}",
            "b.ox": "pub fn value()->i32{return crate::b::local();}fn local()->i32{return 1;}",
        }),
        ("function-imports", 0, True, {
            "main.ox": "use crate::a::value as answer;mod a;mod b;use crate::b::extra;"
                       "fn base()->i32{return 41;}fn main()->i32{return answer()+extra();}",
            "a.ox": "use crate::base as seed;pub fn value()->i32{return seed();}",
            "b.ox": "pub fn extra()->i32{return 1;}",
        }),
        ("private-import", 65, True, {
            "main.ox": "mod a;use crate::a::hidden;fn main()->i32{return 42;}",
            "a.ox": "fn hidden()->i32{return 42;}",
        }),
        ("duplicate-target-import", 65, True, {
            "main.ox": "mod a;use crate::a::value as first;use crate::a::value as second;"
                       "fn main()->i32{return first();}",
            "a.ox": "pub fn value()->i32{return 42;}",
        }),
        ("shadowed-import", 65, True, {
            "main.ox": "mod a;use crate::a::value as amount;"
                       "fn main()->i32{let amount=42;return amount;}",
            "a.ox": "pub fn value()->i32{return 42;}",
        }),
        ("unknown-import", 65, True, {
            "main.ox": "mod a;use crate::a::missing;fn main()->i32{return 42;}",
            "a.ox": "pub fn value()->i32{return 42;}",
        }),
        ("private-export", 65, True, {
            "main.ox": "mod a;fn main()->i32{return crate::a::hidden();}",
            "a.ox": "fn hidden()->i32{return 42;}",
        }),
        ("duplicate-module", 65, True, {
            "main.ox": "mod a;mod a;fn main()->i32{return 42;}",
            "a.ox": "pub fn value()->i32{return 42;}",
        }),
        ("missing-module", 66, True, {
            "main.ox": "mod a;fn main()->i32{return crate::a::value();}",
        }),
        ("nested-modules", 0, True, {
            "main.ox": "mod a;mod b;use crate::a::detail::value as left;"
                       "fn main()->i32{return left()+crate::b::detail::value();}",
            "a.ox": "pub mod detail;fn base()->i32{return 40;}",
            "a/detail.ox": "pub mod inner;pub fn value()->i32{return crate::a::detail::inner::one()+crate::a::base();}",
            "a/detail/inner.ox": "pub fn one()->i32{return 1;}",
            "b.ox": "pub mod detail;",
            "b/detail.ox": "pub fn value()->i32{return 1;}",
        }),
        ("private-module-in-own-subtree", 0, True, {
            "main.ox": "mod a;fn main()->i32{return crate::a::result();}",
            "a.ox": "mod detail;pub fn result()->i32{return crate::a::detail::value();}",
            "a/detail.ox": "pub fn value()->i32{return 42;}",
        }),
        ("private-module-call", 65, True, {
            "main.ox": "mod a;fn main()->i32{return crate::a::detail::value();}",
            "a.ox": "mod detail;",
            "a/detail.ox": "pub fn value()->i32{return 42;}",
        }),
        ("private-module-import", 65, True, {
            "main.ox": "mod a;use crate::a::detail::value;fn main()->i32{return 42;}",
            "a.ox": "mod detail;",
            "a/detail.ox": "pub fn value()->i32{return 42;}",
        }),
        ("private-nested-function", 65, True, {
            "main.ox": "mod a;fn main()->i32{return crate::a::detail::value();}",
            "a.ox": "pub mod detail;",
            "a/detail.ox": "fn value()->i32{return 42;}",
        }),
        ("duplicate-nested-module", 65, True, {
            "main.ox": "mod a;fn main()->i32{return 42;}",
            "a.ox": "mod detail;mod Detail;",
            "a/detail.ox": "",
        }),
        ("missing-nested-module", 66, True, {
            "main.ox": "mod a;fn main()->i32{return 42;}",
            "a.ox": "mod nested;",
        }),
        ("repeated-entry-module", 65, True, {
            "main.ox": "mod main;fn main()->i32{return 42;}",
        }),
        ("maximum-module-depth", 0, True, {
            "main.ox": "mod a;fn main()->i32{return crate::" + "a::" * 32 + "value();}",
            **{"a/" * depth + "a.ox": "pub mod a;" for depth in range(31)},
            "a/" * 31 + "a.ox": "pub fn value()->i32{return 42;}",
        }),
        ("module-depth-limit", 68, True, {
            "main.ox": "mod a;fn main()->i32{return 42;}",
            **{"a/" * depth + "a.ox": "mod a;" for depth in range(33)},
        }),
        ("combined-input-limit", 68, False, {
            "main.ox": "mod a;fn main()->i32{return 42;}",
            "a.ox": " " * SOURCE_BYTE_LIMIT,
        }),
        ("module-local-records", 0, True, {
            "main.ox": "mod data;#[derive(Copy)]struct Row{local:i32}"
                       "fn main()->i32{let value=Row{local:40};return value.local+crate::data::amount();}",
            "data.ox": "#[derive(Copy)]struct Row{value:i32}"
                       "fn make()->Row{return Row{value:2};}"
                       "pub fn amount()->i32{let value=make();return value.value;}",
        }),
        ("record-not-visible-in-a-different-module", 65, True, {
            "main.ox": "mod data;fn main()->i32{let value=Row{value:42};return value.value;}",
            "data.ox": "#[derive(Copy)]struct Row{value:i32}",
        }),
        ("public-copy-records", 0, True, {
            "main.ox": "mod data;fn get(value:crate::data::Row)->i32{return value.number;}"
                       "fn main()->i32{let mut row:crate::data::Row=crate::data::Row{number:1};"
                       "row.number=2;let other=crate::data::open();return get(row)+other.number;}",
            "data.ox": "#[derive(Copy)]pub struct Row{pub number:i32}"
                       "pub fn open()->Row{return Row{number:40};}",
        }),
        ("public-owned-record", 0, True, {
            "main.ox": "mod data;fn identity(row:crate::data::Row)->crate::data::Row{return row;}"
                       "fn main()->i32{let row=identity(crate::data::open());return row.number;}",
            "data.ox": "pub struct Row{pub number:i32,bytes:[u8;2]}"
                       "pub fn open()->Row{return Row{number:42,bytes:[1u8,2u8]};}",
        }),
        ("aliased-record-import", 0, True, {
            "main.ox": "use crate::data::Row as Entry;mod data;"
                       "fn id(row:Entry)->Entry{return row;}"
                       "fn main()->i32{let Entry{number:answer}=id(Entry{number:42});return answer;}",
            "data.ox": "#[derive(Copy)]pub struct Row{pub number:i32}",
        }),
        ("cross-module-record-borrows", 0, True, {
            "main.ox": "mod data;use crate::data::Row as Entry;"
                       "fn update(row:&mut Entry)->(){crate::data::add(&mut *row,40);return;}"
                       "fn main()->i32{let mut row=crate::data::open();update(&mut row);"
                       "return crate::data::read(&row);}",
            "data.ox": "pub struct Row{number:i32,bytes:[u8;2]}"
                       "pub fn open()->Row{return Row{number:2,bytes:[1u8,2u8]};}"
                       "pub fn read(row:&crate::data::Row)->i32{return row.number;}"
                       "pub fn add(row:&mut Row,change:i32)->(){row.number=read(&*row)+change;return;}",
        }),
        ("repeated-shared-record-borrows", 0, True, {
            "main.ox": "struct Row{value:i32}"
                       "fn total(a:&Row,b:&Row)->i32{return a.value+b.value;}"
                       "fn main()->i32{let a=Row{value:14};let previous=total(&a,&a);"
                       "let renamed=a;return previous+renamed.value;}",
        }),
        ("duplicate-mutable-record-borrow", 65, True, {
            "main.ox": "struct Row{value:i32}"
                       "fn total(a:&mut Row,b:&mut Row)->i32{return a.value+b.value;}"
                       "fn main()->i32{let mut a=Row{value:21};return total(&mut a,&mut a);}",
        }),
        ("record-shared-borrow-cannot-write", 65, True, {
            "main.ox": "struct Row{value:i32}"
                       "fn update(row:&Row)->(){row.value=42;return;}"
                       "fn main()->i32{let row=Row{value:0};update(&row);return row.value;}",
        }),
        ("record-shared-borrow-cannot-upgrade", 65, True, {
            "main.ox": "struct Row{value:i32}"
                       "fn update(row:&mut Row)->(){row.value=42;return;}"
                       "fn wrap(row:&Row)->(){update(&mut *row);return;}"
                       "fn main()->i32{let row=Row{value:0};wrap(&row);return row.value;}",
        }),
        ("record-move-while-borrowed", 65, True, {
            "main.ox": "struct Row{value:i32}"
                       "fn take(row:Row)->i32{return row.value;}"
                       "fn total(row:&Row,amount:i32)->i32{return row.value+amount;}"
                       "fn main()->i32{let row=Row{value:21};return total(&row,take(row));}",
        }),
        ("record-borrow-return", 65, True, {
            "main.ox": "struct Row{value:i32}"
                       "fn escape(row:&Row)->&Row{return row;}fn main()->i32{return 42;}",
        }),
        ("private-field-through-record-borrow", 65, True, {
            "main.ox": "mod data;fn read(row:&crate::data::Row)->i32{return row.hidden;}"
                       "fn main()->i32{let row=crate::data::open();return read(&row);}",
            "data.ox": "pub struct Row{hidden:i32}pub fn open()->Row{return Row{hidden:42};}",
        }),
        ("disjoint-array-field-borrows", 0, True, {
            "main.ox": "struct Pair{left:[i32;2],number:i32,right:[i32;2]}"
                       "fn write(left:&mut [i32],right:&mut [i32],amount:i32)->i32{"
                       "left[0]=left[0]+amount;right[0]=right[0]+1;return left[0]+right[0];}"
                       "fn main()->i32{let mut row=Pair{left:[0,10],number:20,right:[11,0]};"
                       "return write(&mut row.left[1..2],&mut row.right[0..1],row.number);}",
        }),
        ("array-field-through-borrowed-record", 0, True, {
            "main.ox": "mod rows;fn main()->i32{return crate::rows::answer();}",
            "rows.ox": "struct Row{before:i64,values:[i32;3],after:bool}"
                       "fn write(values:&mut [i32])->(){values[0]=42;return;}"
                       "fn first(values:&[i32])->i32{return values[0];}"
                       "fn update(row:&mut Row)->(){write(&mut *row.values[1..2]);return;}"
                       "fn read(row:&Row)->i32{return first(&*row.values[1..3]);}"
                       "pub fn answer()->i32{let mut row=Row{before:11i64,values:[3,2,1],after:true};"
                       "update(&mut row);if row.before!=11i64||!row.after{return 0;}return read(&row);}",
        }),
        ("overlapping-array-field-borrows", 65, True, {
            "main.ox": "struct Pair{left:[i32;2],right:[i32;2]}"
                       "fn total(a:&mut [i32],b:&[i32])->i32{return a[0]+b[0];}"
                       "fn main()->i32{let mut row=Pair{left:[21,0],right:[0,21]};"
                       "return total(&mut row.left[0..1],&row.left);}",
        }),
        ("array-field-borrow-overlaps-record", 65, True, {
            "main.ox": "struct Row{values:[i32;1],number:i32}"
                       "fn total(values:&mut [i32],row:&Row)->i32{return values[0]+row.number;}"
                       "fn main()->i32{let mut row=Row{values:[21],number:21};"
                       "return total(&mut row.values,&row);}",
        }),
        ("private-array-field-borrow", 65, True, {
            "main.ox": "mod rows;fn first(values:&[i32])->i32{return values[0];}"
                       "fn main()->i32{let row=crate::rows::open();return first(&row.values);}",
            "rows.ox": "pub struct Row{values:[i32;1]}pub fn open()->Row{return Row{values:[42]};}",
        }),
        ("owned-struct-composition", 0, True, {
            "main.ox": "mod rows;use crate::rows::Batch;"
                       "fn consume(batch:Batch)->i32 {let Batch{pad:extra,row:item}=batch;"
                       "return crate::rows::amount(item)+extra;}"
                       "fn main()->i32{return consume(crate::rows::open());}",
            "rows.ox": "pub struct Row{count:i32,chunk:[u8;2]}"
                       "pub struct Batch{pub pad:i32,pub row:Row}"
                       "pub fn open()->Batch{return Batch{pad:2,row:Row{count:40,chunk:[1u8,2u8]}};}"
                       "pub fn amount(row:Row)->i32{return row.count;}",
        }),
        ("copy-struct-composition", 0, True, {
            "main.ox": "#[derive(Copy)]struct Row{number:i32}"
                       "#[derive(Copy)]struct Batch{row:Row}"
                       "fn read(batch:Batch)->i32{let Batch{row:item}=batch;return item.number;}"
                       "fn main()->i32{let item=Batch{row:Row{number:21}};return read(item)+read(item);}",
        }),
        ("nested-enum-sibling-modules", 0, True, {
            "main.ox": "mod messages;mod handle;"
                       "use crate::messages::Event;use crate::messages::Payload;"
                       "fn main()->i32{return crate::handle::read(Event::Data(Payload::Pair([20,22])))"
                       "+crate::handle::read(Event::End);}",
            "messages.ox": "pub enum Event{Data(Payload),End}pub enum Payload{Empty,Pair([i32;2])}",
            "handle.ox": "use crate::messages::Event;use crate::messages::Payload;"
                         "pub fn read(value:Event)->i32{match value{Event::Data(inner)=>{match inner{"
                         "Payload::Pair(pair)=>{return pair[0]+pair[1];},Payload::Empty=>{return 1;},"
                         "}},Event::End=>{return 0;},}}",
        }),
        ("nested-enum-owns-buffer", 0, True, {
            "main.ox": """
use alloc::bytes::ByteBuf;
use alloc::bytes::new;
use alloc::bytes::try_resize;
use alloc::bytes::len;
enum Body{Bytes(ByteBuf),Empty}
enum Packet{Data(Body),End}
fn packet()->Packet{
    let mut storage=new();
    try_resize(&mut storage,42,1u8);
    return Packet::Data(Body::Bytes(storage));
}
fn main()->i32{
    for i in 0..80{
        let mut p=packet();
        p=Packet::Data(Body::Empty);
        p=packet();
        packet();
    }
    let output=packet();
    match output{
        Packet::Data(body)=>{match body{
            Body::Bytes(bytes)=>{return len(&bytes);},
            Body::Empty=>{return 2;},
        }},
        Packet::End=>{return 3;},
    }
}
""",
        }),
        ("nested-enum-no-reuse", 65, True, {
            "main.ox": "enum Inner{Number(i32)}enum Outer{Item(Inner)}"
                       "fn main()->i32{let data=Inner::Number(42);let first=Outer::Item(data);"
                       "let second=Outer::Item(data);return 0;}",
        }),
        ("nested-enum-inaccessible-payload", 65, True, {
            "main.ox": "mod rows;fn main()->i32{return 0;}",
            "rows.ox": "enum Detail{Value(i32)}pub enum Item{Data(Detail)}",
        }),
        ("nested-enum-cycle", 65, True, {
            "main.ox": "enum A{Next(B)}enum B{Next(A)}fn main()->i32{return 0;}",
        }),
        ("nested-enum-depth-limit", 68, False, {
            "main.ox": "enum E0{End}" + "".join(f"enum E{i}{{Next(E{i-1})}}" for i in range(1,9))
                       + "fn main()->i32{return 0;}",
        }),
        ("nested-enum-size-limit", 68, False, {
            "main.ox": "enum Inner{Buffer([i64;1024])}enum Outer{A(Inner),B(Inner),C(Inner),D(Inner)}"
                       "fn main()->i32{return 0;}",
        }),
        ("empty-array-nonempty-type", 65, True, {
            "main.ox": "fn main()->i32{let data:[i32;1]=[];return 0;}",
        }),
        ("empty-array-needs-element-type", 65, True, {
            "main.ox": "fn main()->i32{let data=[];return 0;}",
        }),
        ("composed-struct-enum-payload", 0, True, {
            "main.ox": "struct Inner{number:i32}struct Outer{inner:Inner}"
                       "enum Message{Empty,Data(Outer)}fn main()->i32{"
                       "let message=Message::Data(Outer{inner:Inner{number:42}});"
                       "match message{Message::Empty=>{return 0;},Message::Data(data)=>{"
                       "let Outer{inner:item}=data;return item.number;},}}",
        }),
        ("copy-struct-cannot-contain-owned-struct", 65, True, {
            "main.ox": "struct Inner{number:i32}#[derive(Copy)]struct Outer{inner:Inner}"
                       "fn main()->i32{return 42;}",
        }),
        ("composed-struct-opaque-field", 0, True, {
            "main.ox": "mod rows;fn main()->i32{return crate::rows::read(crate::rows::open());}",
            "rows.ox": "struct Internal{number:i32}pub struct Public{detail:Internal}"
                       "pub fn open()->Public{return Public{detail:Internal{number:42}};}"
                       "pub fn read(row:Public)->i32{let Public{detail:item}=row;return item.number;}",
        }),
        ("composed-struct-private-type-exposure", 65, True, {
            "main.ox": "mod rows;use crate::rows::Public;"
                       "fn main()->i32{let Public{detail:item}=crate::rows::open();return 42;}",
            "rows.ox": "struct Internal{number:i32}pub struct Public{pub detail:Internal}"
                       "pub fn open()->Public{return Public{detail:Internal{number:42}};}",
        }),
        ("composed-struct-private-inner-field", 65, True, {
            "main.ox": "mod rows;use crate::rows::Public;"
                       "fn main()->i32{let Public{detail:item}=crate::rows::open();return item.number;}",
            "rows.ox": "pub struct Internal{number:i32}pub struct Public{pub detail:Internal}"
                       "pub fn open()->Public{return Public{detail:Internal{number:42}};}",
        }),
        ("composed-struct-depth-limit", 68, False, {
            "main.ox": "struct Part0{number:i32}"
                       + "".join(f"struct Part{n}{{inner:Part{n-1}}}" for n in range(1, 9))
                       + "fn main()->i32{return 42;}",
        }),
        ("composed-struct-extent-limit", 68, False, {
            "main.ox": "struct Chunk{data:[i64;1024]}"
                       "struct Pair{first:Chunk,second:Chunk}"
                       "struct Batch{a:Pair,b:Pair,c:Pair}fn main()->i32{return 42;}",
        }),
        ("empty-owned-struct-transfers", 0, True, {
            "main.ox": "struct Empty{}struct Pair{a:Empty,b:Empty}"
                       "fn take(value:Empty)->i32{let Empty{}=value;return 21;}"
                       "fn main()->i32{let pair=Pair{a:Empty{},b:Empty{}};"
                       "let Pair{a:first,b:second}=pair;return take(first)+take(second);}",
        }),
        ("empty-copy-struct-retains-identity", 0, True, {
            "main.ox": "mod data;use crate::data::Marker;"
                       "fn main()->i32{let mark=Marker{};return crate::data::count(mark)+crate::data::count(mark);}",
            "data.ox": "#[derive(Copy)]pub struct Marker{}"
                       "pub fn count(marker:Marker)->i32{let Marker{}=marker;return 21;}",
        }),
        ("empty-struct-as-enum-payload", 0, True, {
            "main.ox": "struct Empty{}enum Choice{None,Some(Empty)}"
                       "fn main()->i32{let result=Choice::Some(Empty{});"
                       "match result{Choice::None=>{return 0;},Choice::Some(item)=>{let Empty{}=item;return 42;},}}",
        }),
        ("empty-struct-is-still-owned", 65, True, {
            "main.ox": "struct Empty{}fn main()->i32{let value=Empty{};"
                       "let Empty{}=value;let Empty{}=value;return 42;}",
        }),
        ("empty-struct-types-are-distinct", 65, True, {
            "main.ox": "struct First{}struct Second{}"
                       "fn number(mark:First)->i32{return 42;}fn main()->i32{return number(Second{});}",
        }),
        ("nested-scalar-fields-through-owner-and-borrow", 0, True, {
            "main.ox": "struct Leaf{prefix:u8,number:i32}"
                       "struct Mid{wide:i64,leaf:Leaf}struct Whole{mid:Mid,tail:bool}"
                       "fn add(value:&mut Whole)->(){value.mid.leaf.number=value.mid.leaf.number+1;return;}"
                       "fn main()->i32{let mut whole=Whole{mid:Mid{wide:23i64,leaf:Leaf{prefix:7u8,number:1}},tail:true};"
                       "whole.mid.leaf.number=41;add(&mut whole);if !whole.tail||whole.mid.wide!=23i64"
                       "||whole.mid.leaf.prefix!=7u8{return 0;}return whole.mid.leaf.number;}",
        }),
        ("nested-field-access-with-disjoint-array-borrow", 0, True, {
            "main.ox": "struct Detail{amount:i32}struct Product{numbers:[i32;2],detail:Detail}"
                       "fn fill(numbers:&mut [i32],amount:i32)->i32{numbers[0]=amount;return numbers[0];}"
                       "fn main()->i32{let mut product=Product{numbers:[0,0],detail:Detail{amount:42}};"
                       "return fill(&mut product.numbers,product.detail.amount);}",
        }),
        ("nested-private-scalar-field", 65, True, {
            "main.ox": "mod types;fn main()->i32{let row=crate::types::open();return row.part.number;}",
            "types.ox": "pub struct Part{number:i32}pub struct Row{pub part:Part}"
                        "pub fn open()->Row{return Row{part:Part{number:42}};}",
        }),
        ("nested-field-cannot-write-through-shared-borrow", 65, True, {
            "main.ox": "struct Part{number:i32}struct Row{part:Part}"
                       "fn set(row:&Row)->(){row.part.number=42;return;}"
                       "fn main()->i32{let row=Row{part:Part{number:0}};set(&row);return 42;}",
        }),
        ("nested-field-owner-moved-on-assignment", 65, True, {
            "main.ox": "struct Part{number:i32}struct Row{part:Part}"
                       "fn take(row:Row)->i32{return row.part.number;}"
                       "fn main()->i32{let mut row=Row{part:Part{number:42}};"
                       "row.part.number=take(row);return 42;}",
        }),
        ("disjoint-nested-record-borrows", 0, True, {
            "main.ox": "struct Item{value:i32}struct Pair{left:Item,right:Item}struct Row{pair:Pair}"
                       "fn change(left:&mut Item,right:&mut Item)->i32{"
                       "left.value=left.value+10;right.value=right.value+20;return left.value+right.value;}"
                       "fn relay(row:&mut Row)->i32{return change(&mut *row.pair.left,&mut *row.pair.right);}"
                       "fn main()->i32{let mut row=Row{pair:Pair{left:Item{value:5},right:Item{value:7}}};"
                       "return relay(&mut row);}",
        }),
        ("disjoint-nested-array-projections", 0, True, {
            "main.ox": "struct Samples{values:[i32;3],other:[i32;2]}struct Data{samples:Samples}"
                       "fn mutate(values:&mut [i32],other:&mut [i32])->i32{"
                       "values[0]=values[0]+1;other[0]=other[0]+2;return values[0]+other[0];}"
                       "fn relay(data:&mut Data)->i32{return mutate(&mut *data.samples.values[1..2],"
                       "&mut *data.samples.other[0..1]);}"
                       "fn main()->i32{let mut data=Data{samples:Samples{values:[0,19,0],other:[20,0]}};"
                       "return relay(&mut data);}",
        }),
        ("nested-record-loan-overlaps-parent", 65, True, {
            "main.ox": "struct Item{value:i32}struct Pair{left:Item,right:Item}struct Row{pair:Pair}"
                       "fn evaluate(whole:&Pair,part:&mut Item)->i32{return whole.left.value+part.value;}"
                       "fn main()->i32{let mut row=Row{pair:Pair{left:Item{value:21},right:Item{value:21}}};"
                       "return evaluate(&row.pair,&mut row.pair.left);}",
        }),
        ("nested-record-loan-overlaps-later-parent", 65, True, {
            "main.ox": "struct Item{value:i32}struct Pair{left:Item,right:Item}struct Row{pair:Pair}"
                       "fn evaluate(part:&mut Item,whole:&Pair)->i32{return part.value+whole.left.value;}"
                       "fn main()->i32{let mut row=Row{pair:Pair{left:Item{value:21},right:Item{value:21}}};"
                       "return evaluate(&mut row.pair.left,&row.pair);}",
        }),
        ("nested-loan-overlaps-later-field-read", 65, True, {
            "main.ox": "struct Item{value:i32}struct Pair{left:Item,right:Item}struct Row{pair:Pair}"
                       "fn evaluate(part:&mut Item,old:i32)->i32{return part.value+old;}"
                       "fn main()->i32{let mut row=Row{pair:Pair{left:Item{value:21},right:Item{value:21}}};"
                       "return evaluate(&mut row.pair.left,row.pair.left.value);}",
        }),
        ("argument-count-wrong-arity", 65, True, {
            "main.ox": "use std::env::arg_count;fn main()->i32{return arg_count(1);}",
        }),
        ("argument-count-alias-shadowing", 65, True, {
            "main.ox": "use std::env::arg_count as total;"
                       "fn main()->i32{let total=42;return total;}",
        }),
        ("forward-copy-record-fields", 0, True, {
            "main.ox": "#[derive(Copy)]struct Parent{child:Child}"
                       "#[derive(Copy)]struct Child{number:i32}"
                       "fn read(parent:Parent)->i32{return parent.child.number;}"
                       "fn main()->i32{let value=Parent{child:Child{number:21}};return read(value)+read(value);}",
        }),
        ("forward-record-field-import", 0, True, {
            "main.ox": "mod parts;use crate::parts::Leaf as Entry;struct Parent{child:Entry}"
                       "fn main()->i32{let value=Parent{child:crate::parts::open()};return value.child.number;}",
            "parts.ox": "pub struct Leaf{pub number:i32}pub fn open()->Leaf{return Leaf{number:42};}",
        }),
        ("forward-struct-enum-payload", 0, True, {
            "main.ox": "enum Command{None,Send(Body)}struct Body{number:i32}"
                       "fn main()->i32{let value=Command::Send(Body{number:42});"
                       "match value{Command::None=>{return 0;},Command::Send(body)=>{return body.number;},}}",
        }),
        ("recursive-record-layout", 65, True, {
            "main.ox": "struct Node{child:Node}fn read(node:Node)->i32{return 42;}"
                       "fn main()->i32{return 42;}",
        }),
        ("cross-module-record-layout-cycle", 65, True, {
            "main.ox": "mod branches;pub struct Root{branch:crate::branches::Branch}"
                       "fn read(root:Root)->i32{return 42;}fn main()->i32{return 42;}",
            "branches.ox": "pub struct Branch{root:crate::Root}",
        }),
        ("public-enum-import-alias", 0, True, {
            "main.ox": "mod responses;use crate::responses::Reply as Answer;"
                       "fn read(reply:Answer)->i32{match reply{Answer::Missing=>{return 0;},"
                       "Answer::Number(amount)=>{return amount;},}}"
                       "fn main()->i32{return read(crate::responses::open());}",
            "responses.ox": "pub enum Reply{Missing,Number(i32)}"
                            "pub fn open()->Reply{return Reply::Number(42);}",
        }),
        ("public-enum-qualified-constructor-and-match", 0, True, {
            "main.ox": "mod responses;fn main()->i32{let reply=crate::responses::Reply::Number(42);"
                       "match reply{crate::responses::Reply::Number(amount)=>{return amount;},"
                       "crate::responses::Reply::Missing=>{return 0;},}}",
            "responses.ox": "pub enum Reply{Missing,Number(i32)}",
        }),
        ("private-enum-import-rejected", 65, True, {
            "main.ox": "mod responses;use crate::responses::Reply;fn main()->i32{return 42;}",
            "responses.ox": "enum Reply{Missing,Number(i32)}",
        }),
        ("qualified-match-preserves-enum-identity", 65, True, {
            "main.ox": "mod responses;fn main()->i32{let reply=crate::responses::Reply::Number(42);"
                       "match reply{crate::responses::Wrong::Number(amount)=>{return amount;},}}",
            "responses.ox": "pub enum Reply{Number(i32)}pub enum Wrong{Number(i32)}",
        }),
        ("public-enum-private-payload", 65, True, {
            "main.ox": "mod responses;fn main()->i32{let reply=crate::responses::open();"
                       "match reply{crate::responses::Reply::Number(amount)=>{return 42;},}}",
            "responses.ox": "struct Hidden{value:i32}pub enum Reply{Number(Hidden)}"
                            "pub fn open()->Reply{return Reply::Number(Hidden{value:42});}",
        }),
        ("standard-io-status-identities-are-distinct", 65, True, {
            "main.ox": "use std::io::ReadSomeStatus;use std::io::WriteSomeStatus;"
                       "fn main()->i32{let value=WriteSomeStatus::Written(42);"
                       "match value{ReadSomeStatus::Data(n)=>{return n;},"
                       "ReadSomeStatus::Eof=>{return 0;},ReadSomeStatus::Error(e)=>{return 0;},}}",
        }),
        ("byte-buffer-moves-and-borrows", 0, True, {
            "main.ox": '''
mod buffers;
use alloc::bytes::ByteBuf;
use alloc::bytes::len;
use alloc::bytes::allocation_id as identify;
use alloc::bytes::try_reserve;
use alloc::bytes::truncate;
use alloc::bytes::take;
fn view(bytes:&[u8])->i32{
    let first=bytes[0];
    let second=bytes[1];
    return first.to_i32()+second.to_i32();
}
fn set_first(bytes:&mut [u8])->i32{
    bytes[0]=5u8;
    let first=bytes[0];
    return first.to_i32();
}
fn choose(value:ByteBuf)->ByteBuf{return value;}
fn main()->i32{
    let mut bytes=crate::buffers::make();
    let original=identify(&bytes);
    let mut moved=choose(take(&mut bytes));
    if len(&bytes)!=0||len(&moved)!=5{return 1;}
    if original==0i64||identify(&bytes)!=0i64||identify(&moved)!=original{return 3;}
    truncate(&mut moved,4);
    let score=set_first(&mut moved)+view(&moved[2..4]);
    if identify(&moved)!=original{return 4;}
    if !crate::buffers::grew(try_reserve(&mut moved,128)){return 5;}
    let grown=identify(&moved);
    if grown==original||grown==0i64{return 6;}
    moved=crate::buffers::make();
    crate::buffers::make();
    if len(&moved)!=5{return 2;}
    if identify(&moved)==grown||identify(&moved)==original{return 7;}
    return score;
}
''',
            "buffers.ox": '''
use alloc::bytes::ByteBuf;
use alloc::bytes::GrowStatus;
use alloc::bytes::new;
use alloc::bytes::capacity;
use alloc::bytes::try_reserve;
use alloc::bytes::try_resize;
use alloc::bytes::try_push;
use alloc::bytes::try_extend;
pub fn grew(status:GrowStatus)->bool{
    match status{GrowStatus::Ok=>{return true;},
    GrowStatus::CapacityOverflow=>{return false;},GrowStatus::AllocationFailed=>{return false;},
    GrowStatus::MemoryLimit=>{return false;},}
}
fn fill(bytes:&mut ByteBuf)->bool{
    if !grew(try_reserve(&mut *bytes,8))||capacity(&*bytes)<8{return false;}
    if !grew(try_resize(&mut *bytes,2,11u8))||!grew(try_push(&mut *bytes,7u8)){return false;}
    let extra=b"\\x1eZ";
    return grew(try_extend(&mut *bytes,&extra));
}
pub fn make()->ByteBuf{
    let mut bytes=new();
    if !fill(&mut bytes){return new();}
    return bytes;
}
''',
        }),
        ("byte-buffer-drop-on-control-flow", 0, True, {
            "main.ox": '''
use alloc::bytes::ByteBuf;
use alloc::bytes::GrowStatus;
use alloc::bytes::new;
use alloc::bytes::try_reserve;
fn reserve(buffer:&mut ByteBuf)->bool{
    let status=try_reserve(&mut *buffer,2097152);
    match status{GrowStatus::Ok=>{return true;},GrowStatus::CapacityOverflow=>{return false;},
    GrowStatus::AllocationFailed=>{return false;},GrowStatus::MemoryLimit=>{return false;},}
}
fn dispose(buffer:ByteBuf)->(){return;}
fn exercise(transfer:bool)->i32{
    let mut outer=new();
    if !reserve(&mut outer){return 1;}
    if transfer{dispose(outer);}
    for i in 0..12{
        let mut nested=new();
        if !reserve(&mut nested){return 2;}
        if i==11{break;}
        if i%2==0{continue;}
    }
    return 42;
}
fn main()->i32{
    if exercise(true)!=42{return 3;}
    return exercise(false);
}
''',
        }),
        ("return-moves-an-owner-out-of-a-loop", 0, True, {
            "main.ox": '''
use alloc::bytes::ByteBuf;
use alloc::bytes::len;
use alloc::bytes::new;
use alloc::bytes::try_resize;
fn work(again:bool)->ByteBuf{
    let mut value=new();
    while again{
        try_resize(&mut value,42,7u8);
        return value;
    }
    return value;
}
fn main()->i32{let result=work(true);return len(&result);}
''',
        }),
        ("byte-buffer-refuses-stale-owner", 65, True, {
            "main.ox": "use alloc::bytes::new;use alloc::bytes::len;"
                       "fn main()->i32{let bytes=new();let moved=bytes;return len(&bytes);}",
        }),
        ("byte-buffer-refuses-overlapping-loans", 65, True, {
            "main.ox": "use alloc::bytes::new;use alloc::bytes::try_extend;"
                       "fn main()->i32{let mut bytes=new();"
                       "try_extend(&mut bytes,&bytes[0..0]);return 42;}",
        }),
        ("owned-record-fields-can-be-borrowed-and-moved", 0, True, {
            "main.ox": '''
use alloc::bytes::ByteBuf;
use alloc::bytes::new;
use alloc::bytes::try_resize;
use alloc::bytes::take;
use alloc::bytes::len;
struct Pair{left:ByteBuf,right:ByteBuf}
struct Envelope{data:Pair}
fn sum(left:&mut [u8],right:&mut [u8])->i32{
    left[0]=19u8;
    right[0]=23u8;
    let a=left[0];
    let b=right[0];
    return a.to_i32()+b.to_i32();
}
fn measure(owner:&mut Envelope)->i32{
    try_resize(&mut *owner.data.left,1,0u8);
    try_resize(&mut *owner.data.right,1,0u8);
    let score=sum(&mut *owner.data.left,&mut *owner.data.right);
    let extracted_buffer=take(&mut *owner.data.right);
    if len(&*owner.data.right)!=0||len(&extracted_buffer)!=1{return 1;}
    return score;
}
fn main()->i32{
    let mut item=Envelope{data:Pair{left:new(),right:new()}};
    let score=measure(&mut item);
    let Envelope{data:extracted}=item;
    let Pair{left:previous,right:empty}=extracted;
    if len(&previous)!=1||len(&empty)!=0{return 2;}
    return score;
}
''',
        }),
        ("active-enum-payloads-release-owned-fields", 0, True, {
            "main.ox": '''
use alloc::bytes::ByteBuf;
use alloc::bytes::new;
use alloc::bytes::try_resize;
use alloc::bytes::len;
struct Record{data:ByteBuf}
enum Parcel{Bytes(ByteBuf),Empty,Wrapped(Record)}
fn make(which:i32)->Parcel{
    let mut buffer=new();
    try_resize(&mut buffer,64,1u8);
    if which==0{return Parcel::Bytes(buffer);}
    if which==1{return Parcel::Wrapped(Record{data:buffer});}
    return Parcel::Empty;
}
fn main()->i32{
    for variant in 0..3{
        let value=make(variant);
        match value{
            Parcel::Bytes(bytes)=>{if len(&bytes)!=64{return 1;}},
            Parcel::Empty=>{},
            Parcel::Wrapped(record)=>{if len(&record.data)!=64{return 2;}},
        }
        make(variant);
    }
    return 42;
}
''',
        }),
        ("owned-byte-fields-cannot-derive-copy", 65, True, {
            "main.ox": "use alloc::bytes::ByteBuf;"
                       "#[derive(Copy)]struct Pair{left:ByteBuf}fn main()->i32{return 42;}",
        }),
        ("owned-byte-field-refuses-overlapping-loans", 65, True, {
            "main.ox": "use alloc::bytes::ByteBuf;use alloc::bytes::new;use alloc::bytes::try_extend;"
                       "struct Packet{bytes:ByteBuf}fn main()->i32{let mut value=Packet{bytes:new()};"
                       "try_extend(&mut value.bytes,&value.bytes[0..0]);return 42;}",
        }),
        ("scalar-vector-ownership-growth-and-slices", 0, True, {
            "main.ox": '''
use alloc::vec::Vec as Numbers;
use alloc::vec::GrowStatus;
use alloc::vec::new;
use alloc::vec::len;
use alloc::vec::capacity;
use alloc::vec::try_reserve;
use alloc::vec::try_resize;
use alloc::vec::try_push;
use alloc::vec::try_extend;
use alloc::vec::take;
use alloc::vec::truncate;
struct Batch{values:Numbers<i32>}
fn success(status:GrowStatus)->bool{
    match status{GrowStatus::Ok=>{return true;},GrowStatus::CapacityOverflow=>{return false;},
    GrowStatus::AllocationFailed=>{return false;},GrowStatus::MemoryLimit=>{return false;},}
}
fn first(view:&[i32])->i32{return view[0];}
fn score(batch:&Batch)->i32{
    if len(&*batch.values)!=4{return 1;}
    return first(&*batch.values[0..1])+first(&*batch.values[1..2])+first(&*batch.values[3..4]);
}
fn main()->i32{
    let mut values:Numbers<i32>=new::<i32>();
    if !success(try_reserve(&mut values,16))||capacity(&values)<16{return 2;}
    if !success(try_resize(&mut values,2,20))||!success(try_push(&mut values,8)){return 3;}
    let tail=[14,9];
    if !success(try_extend(&mut values,&tail)){return 4;}
    values[1]=values[2];
    let mut moved=take(&mut values);
    if len(&values)!=0||len(&moved)!=5{return 5;}
    truncate(&mut moved,4);
    let batch=Batch{values:moved};
    return score(&batch);
}
''',
        }),
        ("scalar-vector-booleans-and-characters", 0, True, {
            "main.ox": '''
use alloc::vec::new;
use alloc::vec::try_push;
fn main()->i32{
    let mut flags=new::<bool>();
    try_push(&mut flags,true);
    try_push(&mut flags,false);
    if !flags[0]||flags[1]{return 1;}
    flags[0]=false;
    if flags[0]{return 2;}
    let mut characters=new::<char>();
    try_push(&mut characters,'雪');
    if characters[0]!='雪'{return 3;}
    return 42;
}
''',
        }),
        ("scalar-vector-refuses-a-different-element-type", 65, True, {
            "main.ox": "use alloc::vec::new;use alloc::vec::try_push;"
                       "fn main()->i32{let mut values=new::<i32>();try_push(&mut values,1i64);return 0;}",
        }),
        ("scalar-vector-refuses-overlapping-loans", 65, True, {
            "main.ox": "use alloc::vec::new;use alloc::vec::try_extend;"
                       "fn main()->i32{let mut values=new::<i32>();try_extend(&mut values,&values);return 0;}",
        }),
        ("scalar-vector-type-alias-conflicts-with-a-record", 65, True, {
            "main.ox": "use alloc::vec::Vec as Items;struct Items{number:i32}"
                       "fn main()->i32{return 42;}",
        }),
        ("nested-vector-field-index-and-length", 0, True, {
            "main.ox": '''
use alloc::vec::Vec;
use alloc::vec::new;
use alloc::vec::try_push;
struct Row{values:Vec<i32>,phase:i32}
struct Table{row:Row}
fn replacement(table:&mut Table)->i32{
    table.row.phase=1;
    return 42;
}
fn select(table:&Table)->i32{
    if table.row.phase==1{return 0;}
    return 9;
}
fn update(table:&mut Table)->i32{
    try_push(&mut *table.row.values,7);
    if table.row.values.len()!=1{return 1;}
    table.row.values[select(&*table)]=replacement(&mut *table);
    return table.row.values[0];
}
fn main()->i32{
    let values=new::<i32>();
    if values.len()!=0{return 2;}
    let mut table=Table{row:Row{values:values,phase:0}};
    return update(&mut table);
}
''',
        }),
        ("nested-vector-field-write-requires-exclusive-access", 65, True, {
            "main.ox": "use alloc::vec::Vec;struct Row{values:Vec<i32>}"
                       "fn replace(row:&Row)->(){row.values[0]=42;}"
                       "fn main()->i32{return 42;}",
        }),
        ("copy-record-vector-preserves-fields-and-padding", 0, True, {
            "main.ox": '''
mod data;
use crate::data::Row;
use alloc::vec::Vec;
use alloc::vec::new;
use alloc::vec::try_push;
use alloc::vec::try_resize;
struct Table{rows:Vec<Row>}
fn read(table:&Table)->i32{
    if table.rows.len()!=2{return 1;}
    let old=table.rows[0];
    if old.ready||old.code!=7u8{return 2;}
    let picked=table.rows[1];
    if !picked.ready{return 3;}
    let number=picked.number;
    let code=picked.code;
    return number.to_i32_checked()+code.to_i32();
}
fn main()->i32{
    let mut table=Table{rows:new::<crate::data::Row>()};
    let initial=crate::data::make(9i64,false,7u8);
    try_push(&mut table.rows,initial);
    try_resize(&mut table.rows,2,initial);
    table.rows[1]=crate::data::make(40i64,true,2u8);
    return read(&table);
}
''',
            "data.ox": '''
#[derive(Copy)] pub struct Empty{}
#[derive(Copy)] pub struct Row{pub ready:bool,pub gap:Empty,pub number:i64,pub code:u8}
pub fn make(number:i64,ready:bool,code:u8)->Row{
    return Row{ready:ready,gap:Empty{},number:number,code:code};
}
''',
        }),
        ("copy-record-vector-with-empty-elements", 0, True, {
            "main.ox": '''
use alloc::vec::new;
use alloc::vec::try_push;
#[derive(Copy)] struct Empty{}
fn score(value:Empty)->i32{return 42;}
fn main()->i32{
    let mut values=new::<Empty>();
    try_push(&mut values,Empty{});
    try_push(&mut values,Empty{});
    if values.len()!=2{return 1;}
    let selected=values[1];
    return score(selected);
}
''',
        }),
        ("copy-record-vector-refuses-another-nominal-type", 65, True, {
            "main.ox": "use alloc::vec::new;use alloc::vec::try_push;"
                       "#[derive(Copy)]struct First{number:i32}#[derive(Copy)]struct Second{number:i32}"
                       "fn main()->i32{let mut values=new::<First>();"
                       "try_push(&mut values,Second{number:42});return 42;}",
        }),
        ("copy-record-slices-project-mutate-and-extend", 0, True, {
            "main.ox": '''
use alloc::vec::new;
use alloc::vec::try_push;
use alloc::vec::try_extend;
#[derive(Copy)]struct Row{active:bool,number:i64,code:u8}
fn read(view:&[Row])->i32{
    if view.len()!=1{return 1;}
    let chosen=view[0];
    if !chosen.active{return 2;}
    let number=chosen.number;
    let code=chosen.code;
    return number.to_i32_checked()+code.to_i32();
}
fn length(view:&[Row])->i32{return view.len();}
fn update(view:&mut [Row])->i32{
    view[0]=Row{active:true,number:40i64,code:2u8};
    return read(&*view[0..1]);
}
fn main()->i32{
    let mut source=new::<Row>();
    let row=Row{active:false,number:1i64,code:0u8};
    try_push(&mut source,row);
    try_push(&mut source,row);
    try_push(&mut source,row);
    if update(&mut source[1..3])!=42{return 3;}
    if length(&source[3..3])!=0{return 4;}
    let mut copied=new::<Row>();
    try_extend(&mut copied,&source[1..2]);
    return read(&copied);
}
''',
        }),
        ("copy-record-slice-signature-without-vector-imports", 0, True, {
            "main.ox": "#[derive(Copy)]struct Row{number:i32}"
                       "fn read(view:&[Row])->i32{let first=view[0];return first.number;}"
                       "fn main()->i32{return 42;}",
        }),
        ("copy-record-slices-preserve-nominal-type", 65, True, {
            "main.ox": "use alloc::vec::new;#[derive(Copy)]struct First{number:i32}"
                       "#[derive(Copy)]struct Second{number:i32}"
                       "fn read(view:&[Second])->i32{return view.len();}"
                       "fn main()->i32{let values=new::<First>();return read(&values);}",
        }),
        ("private-record-import", 65, True, {
            "main.ox": "mod data;use crate::data::Row;fn main()->i32{return 42;}",
            "data.ox": "#[derive(Copy)]struct Row{pub number:i32}",
        }),
        ("private-qualified-record-type", 65, True, {
            "main.ox": "mod data;fn read(value:crate::data::Row)->i32{return 0;}fn main()->i32{return 42;}",
            "data.ox": "#[derive(Copy)]struct Row{pub number:i32}",
        }),
        ("private-record-field-read", 65, True, {
            "main.ox": "mod data;fn main()->i32{let row=crate::data::open();return row.hidden;}",
            "data.ox": "#[derive(Copy)]pub struct Row{hidden:i32}"
                       "pub fn open()->Row{return Row{hidden:42};}",
        }),
        ("private-record-field-write", 65, True, {
            "main.ox": "mod data;fn main()->i32{let mut row=crate::data::open();row.hidden=2;return 42;}",
            "data.ox": "#[derive(Copy)]pub struct Row{hidden:i32}"
                       "pub fn open()->Row{return Row{hidden:42};}",
        }),
        ("private-record-field-construction", 65, True, {
            "main.ox": "mod data;fn main()->i32{let row=crate::data::Row{hidden:42};return 42;}",
            "data.ox": "#[derive(Copy)]pub struct Row{hidden:i32}",
        }),
        ("utf8-module-source", 0, True, {
            "main.ox": "mod data;fn main()->i32{return crate::data::value();}",
            "data.ox": "// 雪\npub fn value()->i32{if '雪'<'🦀'{return 42;}return 0;}",
        }),
    )
    rows = []
    for name, expected, compare, files in cases:
        project = evidence / name
        project.mkdir()
        for relative, code in files.items():
            source_file = project / relative
            source_file.parent.mkdir(parents=True, exist_ok=True)
            source_file.write_text(code, encoding="utf-8")
        source = project / "main.ox"
        command = driver.compiler_command(compiler, source, target)
        compiled = run(command, evidence, timeout)
        row = {"name": name, "compiler": record(project, "compiler", command, compiled), "profiles": []}
        require(compiled.returncode == expected, name + ": unexpected module status")
        if expected == 65:
            check_source_rejection(name, compiled)
        elif expected == 66:
            require(compiled.stderr == INPUT_ERROR, name + ": expected an input diagnostic")
        elif expected == 68:
            require(compiled.stderr == RESOURCE_ERROR, name + ": expected a resource diagnostic")
        if compare:
            command = [str(reference), "run", str(source), "--edition=typed-preview"]
            observed = run(command, evidence, timeout, clear_environment=False)
            row["reference"] = record(project, "reference", command, observed)
            if expected == 0:
                check_native_behavior({"name": name, "kind": "value", "stdout": "42\n"}, observed)
            else:
                require(observed.returncode != 0, name + ": reference accepted invalid modules")
        if expected != 0:
            require(compiled.stdout == b"", name + ": rejected modules emitted LLVM")
            rows.append(row)
            continue
        driver.module_from_result(compiled, target)
        for profile in ("dev", "release"):
            binary = evidence / f"{name}-{profile}"
            receipt = driver.build(compiler, source, clang, runtime, binary,
                                   profile, timeout, project / profile)
            require(receipt["module_sha256"] == hashlib.sha256(compiled.stdout).hexdigest(),
                    name + ": module LLVM bytes changed with the working directory")
            row["profiles"].append(receipt)
        project.rename(evidence / f"{name}-retained")
        require(not project.exists(), name + ": module sources remain at their original path")
        for receipt in row["profiles"]:
            command = [receipt["output"]]
            executed = run(command, evidence, timeout)
            receipt["source_unavailable_run"] = record(evidence, f'{name}-{receipt["profile"]}', command, executed)
            check_native_behavior({"name": name, "kind": "value", "stdout": "42\n"}, executed)
        rows.append(row)
    return rows


def verify_process_entries(compiler: Path, clang: Path, runtime: Path, reference: Path,
                           output: Path, timeout: int) -> list[dict]:
    target = driver.host_target()
    evidence = output / "process-entries"
    evidence.mkdir()
    rows = []
    cases = (
        ("zero", "return 0;", 0, b""),
        ("status-42", "return 42;", 42, b""),
        ("maximum-status", "return 255;", 255, b""),
        ("negative-status", "return -1;", 1, b"process main must return a status in 0..255"),
        ("large-status", "return 256;", 1, b"process main must return a status in 0..255"),
        ("division-error", "let zero=0;return 1/zero;", 1, b"division by zero"),
    )

    def check(name, command, work, status, error, clear_env):
        observed = run(command, work, timeout, clear_environment=clear_env)
        require((observed.returncode, observed.stdout) == (status, b""), name + ": incorrect process outcome")
        require(error in observed.stderr if error else not observed.stderr, name + ": incorrect process diagnostic")
        if error:
            read_fd, write_fd = os.pipe()
            os.close(read_fd)
            try:
                refused = subprocess.run(command, cwd=work, stdin=subprocess.DEVNULL, stdout=subprocess.PIPE,
                                         stderr=write_fd, timeout=timeout, env={} if clear_env else None)
            finally:
                os.close(write_fd)
            require((refused.returncode, refused.stdout) == (74, b""), name + ": closed stderr outcome")
        return record(work, name, command, observed)

    for name, body, status, error in cases:
        work = evidence / name
        work.mkdir()
        source = work / "main.ox"
        source.write_text("fn main()->i32{" + body + "}", encoding="ascii")
        reference_command = [str(reference), "run", str(source), "--edition=typed-preview", "--entry-mode=process"]
        row = {"name": name, "reference": check("reference", reference_command, work, status, error, False),
               "profiles": []}
        for profile in ("dev", "release"):
            built = driver.build(compiler, source, clang, runtime, work / profile, profile,
                                 timeout, work / (profile + "-build"), entry_mode="process")
            require(built["entry_mode"] == "process", "incorrect process build receipt")
            row["profiles"].append(built)
        source.unlink()
        for built in row["profiles"]:
            moved = work / ("moved-" + built["profile"])
            Path(built["output"]).rename(moved)
            built["run"] = check("run-" + built["profile"], [str(moved)], work, status, error, True)
        rows.append(row)

    work = evidence / "invalid-signature"
    work.mkdir()
    source = work / "main.ox"
    source.write_text("fn main()->bool{return true;}", encoding="ascii")
    command = driver.compiler_command(compiler, source, target, "process")
    rejected = run(command, work, timeout)
    check_source_rejection("process return type", rejected, source)
    require(rejected.stdout == b"", "process signature rejection emitted a module")
    rows.append({"name": "invalid-signature", "compiler": record(work, "compiler", command, rejected)})
    return rows


def verify_argument_counts(compiler: Path, clang: Path, runtime: Path, reference: Path,
                           output: Path, timeout: int) -> list[dict]:
    evidence = output / "argument-counts"
    evidence.mkdir()
    source = evidence / "main.ox"
    source.write_text("mod arguments;fn main()->i32{return crate::arguments::count();}", encoding="ascii")
    child = evidence / "arguments.ox"
    child.write_text("use std::env::arg_count as argc;pub fn count()->i32{return argc();}", encoding="ascii")
    samples = ((), ("", "--entry-mode=result"), (os.fsdecode(b"\xff"), "a b", "--"))
    results = []

    def observe(label, command, mode, count, clear_env):
        observed = run(command, evidence, timeout, clear_environment=clear_env)
        expected = (count, b"", b"") if mode == "process" else (0, f"{count}\n".encode(), b"")
        require((observed.returncode, observed.stdout, observed.stderr) == expected,
                label + ": argument count did not match")
        return record(evidence, label, command, observed)

    for entry_mode in ("result", "process"):
        command = [str(reference), "run", str(source), "--edition=typed-preview", f"--entry-mode={entry_mode}", "--"]
        for n, arguments in enumerate(samples):
            results.append(observe(f"{entry_mode}-reference-{n}", [*command, *arguments],
                                   entry_mode, len(arguments) + 1, False))
        for profile in ("dev", "release"):
            name = f"{entry_mode}-{profile}"
            driver.build(compiler, source, clang, runtime, evidence / name, profile,
                         timeout, evidence / (name + "-build"), entry_mode=entry_mode)
    source.unlink()
    child.unlink()
    for entry_mode in ("result", "process"):
        for profile in ("dev", "release"):
            name = f"{entry_mode}-{profile}"
            moved = evidence / ("moved-" + name)
            (evidence / name).rename(moved)
            for n, arguments in enumerate(samples):
                results.append(observe(f"{name}-run-{n}", [str(moved), *arguments],
                                       entry_mode, len(arguments) + 1, True))
    return results


def verify_argument_bytes(compiler: Path, clang: Path, runtime: Path, reference: Path,
                          output: Path, timeout: int) -> list[dict]:
    evidence = output / "argument-bytes"
    evidence.mkdir()
    source = evidence / "main.ox"
    source.write_text(r'''
use std::env::arg_bytes as copy;
use std::env::ArgStatus as Status;
fn count(index:i32,bytes:&mut [u8])->i32{
    let status=copy(index,&mut *bytes);
    match status{
        Status::Copied(n)=>{return n;},
        Status::TooSmall(n)=>{return -n;},
        Status::Missing=>{return -100;},
        Status::TooLong=>{return -101;},
    }
}
fn main()->i32{
    let mut bytes=b"xxxx";
    if count(0,&mut bytes[0..0])>=0{return 1;}
    if count(1,&mut bytes[1..2])!=-2||bytes[1]!=120u8{return 2;}
    if count(1,&mut bytes[1..4])!=2{return 3;}
    if bytes[0]!=120u8||bytes[1]!=255u8||bytes[2]!=65u8||bytes[3]!=120u8{return 4;}
    if count(2,&mut bytes[0..0])!=0{return 5;}
    if count(-1,&mut bytes)!=-100||count(3,&mut bytes)!=-100{return 6;}
    if bytes[0]!=120u8||bytes[1]!=255u8||bytes[2]!=65u8||bytes[3]!=120u8{return 7;}
    return 42;
}
''', encoding="ascii")
    arguments = [os.fsdecode(b"\xffA"), ""]
    results = []
    builds = []

    def observe(label, command, mode, clear_env):
        observed = run([*command, *arguments], evidence, timeout, clear_environment=clear_env)
        expected = (42, b"", b"") if mode == "process" else (0, b"42\n", b"")
        require((observed.returncode, observed.stdout, observed.stderr) == expected,
                label + ": argument bytes did not match")
        results.append(record(evidence, label, [*command, *arguments], observed))

    for mode in ("result", "process"):
        command = [str(reference), "run", str(source), "--edition=typed-preview", f"--entry-mode={mode}", "--"]
        observe(f"{mode}-reference", command, mode, False)
        for profile in ("dev", "release"):
            name = f"{mode}-{profile}"
            driver.build(compiler, source, clang, runtime, evidence / name, profile,
                         timeout, evidence / (name + "-build"), entry_mode=mode)
            builds.append((mode, name))
    source.unlink()
    for mode, name in builds:
        moved = evidence / ("moved-" + name)
        (evidence / name).rename(moved)
        observe(name, [str(moved)], mode, True)
    return results


def verify_fixed_io(compiler: Path, clang: Path, runtime: Path, reference: Path,
                    output: Path, timeout: int) -> list[dict]:
    evidence = output / "fixed-io"
    evidence.mkdir()
    source = evidence / "main.ox"
    source.write_text("""
use std::io::read_stdin as receive;
use std::io::ReadStatus as Read;
use std::io::write_stdout as send;
use std::io::WriteStatus as Write;
fn read_count(status:Read,capacity:i32)->i32{
    match status{Read::Full=>{return capacity;},Read::IoError=>{return -1;},Read::Eof(n)=>{return n;},}
}
fn main()->i32{
    let mut empty:[i32;0]=[];
    if read_count(receive(&mut empty),0)!=0{return 70;}
    let zero=send(&empty);
    match zero{
        Write::Complete=>{},
        Write::InvalidInput=>{return 71;},
        Write::IoError(n)=>{return 72;},
    }
    let negative=[10,-1];
    let rejected=send(&negative);
    match rejected{
        Write::InvalidInput=>{},
        Write::Complete=>{return 77;},
        Write::IoError(n)=>{return 78;},
    }
    let bad=[42,255,256];
    let invalid=send(&bad);
    match invalid{
        Write::InvalidInput=>{},
        Write::Complete=>{return 79;},
        Write::IoError(n)=>{return 80;},
    }
    let mut data=[97,98,99,100];
    let n=read_count(receive(&mut data),4);
    let sent=send(&data);
    match sent{
        Write::Complete=>{},
        Write::InvalidInput=>{return 81;},
        Write::IoError(count)=>{return 75+count;},
    }
    if n<0{return 74;}
    if n==4{
        let mut last=[0];
        let extra=read_count(receive(&mut last),1);
        if extra==1{return last[0];}
    }
    return n;
}
""", encoding="ascii")
    rows = []

    def observe(name, command, environment):
        for case, payload, expected, status in (
            ("empty", b"", b"abcd", 0),
            ("prefix", b"\xff\x00\r", b"\xff\x00\rd", 3),
            ("full", b"\x00\r\n\xff", b"\x00\r\n\xff", 4),
            ("next", b"test*", b"test", 42),
        ):
            result = subprocess.run(command, cwd=evidence, input=payload, capture_output=True,
                                    timeout=timeout, env=environment)
            require((result.returncode, result.stdout, result.stderr) == (status, expected, b""),
                    name + "-" + case + ": fixed buffer result mismatch: " + repr(result))
            rows.append(record(evidence, name + "-" + case, command, result))

        # A nonblocking descriptor returns EAGAIN after two bytes. Neither
        # successful byte may be visible to the caller after the error.
        reader, writer = os.pipe()
        try:
            os.set_blocking(reader, False)
            require(os.write(writer, b"12") == 2, "short fixture write")
            partial = subprocess.run(command, cwd=evidence, stdin=reader, capture_output=True,
                                     timeout=timeout, env=environment)
        finally:
            os.close(reader)
            os.close(writer)
        require((partial.returncode, partial.stdout, partial.stderr) == (74, b"abcd", b""),
                name + ": partial read changed the buffer: " + repr(partial))
        rows.append(record(evidence, name + "-rollback", command, partial))

        reader, writer = os.pipe()
        os.close(reader)
        try:
            closed = subprocess.run(command, cwd=evidence, input=b"abcd", stdout=writer,
                                    stderr=subprocess.PIPE, timeout=timeout, env=environment)
        finally:
            os.close(writer)
        require((closed.returncode, closed.stderr) == (75, b""),
                name + ": closed stdout did not report zero progress: " + repr(closed))
        closed.stdout = b""
        rows.append(record(evidence, name + "-closed", command, closed))

    observe("reference", [str(reference), "run", str(source), "--edition=typed-preview",
                          "--entry-mode=process"], None)
    command = driver.compiler_command(compiler, source, driver.host_target())
    check_source_rejection("write_stdout requires process mode", run(command, evidence, timeout), source)
    for profile in ("dev", "release"):
        driver.build(compiler, source, clang, runtime, evidence / profile, profile, timeout,
                     evidence / (profile + "-build"), entry_mode="process")
    source.rename(evidence / "retained.ox")
    for profile in ("dev", "release"):
        moved = evidence / ("moved-" + profile)
        (evidence / profile).rename(moved)
        observe(profile, [str(moved)], {})
    source.write_text("""
use std::io::read_stdin;
use std::io::ReadStatus;
fn main()->i32{
    let mut empty:[i32;0]=[];
    let status=read_stdin(&mut empty);
    match status{
        ReadStatus::Full=>{return 39;},
        ReadStatus::Eof(n)=>{return n;},
        ReadStatus::IoError=>{return -2;},
    }
}
""", encoding="ascii")
    for profile in ("dev", "release"):
        driver.build(compiler, source, clang, runtime, evidence / profile, profile, timeout,
                     evidence / (profile + "-read-build"))
    reference_cmd = [str(reference), "run", str(source), "--edition=typed-preview"]
    for name, command in (("reference", reference_cmd), ("dev", [str(evidence / "dev")]),
                          ("release", [str(evidence / "release")])):
        result = run(command, evidence, timeout, clear_environment=name != "reference")
        require((result.returncode, result.stdout, result.stderr) == (0, b"39\n", b""),
                name + ": empty result-mode stdin failed: " + repr(result))
        rows.append(record(evidence, name + "-empty-result", command, result))
    for name, imports, expression in (
        ("shared-input", "read_stdin", "let a=[1];let s=read_stdin(&a);"),
        ("byte-input", "read_stdin", "let mut a=[1u8];let s=read_stdin(&mut a);"),
        ("byte-output", "write_stdout", "let a=[1u8];let s=write_stdout(&a);"),
        ("wrong-status", "write_stdout;use std::io::ReadStatus", "let a=[1];let s:ReadStatus=write_stdout(&a);"),
    ):
        source.write_text(f"use std::io::{imports};fn main()->i32{{{expression}return 0;}}",
                          encoding="ascii")
        command = driver.compiler_command(compiler, source, driver.host_target(), "process")
        result = run(command, evidence, timeout)
        check_source_rejection(name, result, source)
        rows.append(record(evidence, name, command, result))
    return rows


def verify_binary_io(compiler: Path, clang: Path, runtime: Path, reference: Path,
                     output: Path, timeout: int) -> list[dict]:
    evidence = output / "binary-io"
    evidence.mkdir()
    source = evidence / "main.ox"
    source.write_text(r'''
use std::io::ReadSomeStatus as Read;
use std::io::WriteSomeStatus as Write;
use std::io::read_some as input;
use std::io::write_some;
use std::io::write_stderr;
fn read_size(value:Read)->i32{
    match value{Read::Data(n)=>{return n;},Read::Eof=>{return -1;},Read::Error(e)=>{return -2;},}
}
fn main()->i32{
    let mut bytes=b"xxxx";
    if read_size(input(&mut bytes[0..0]))!=0{return 1;}
    if read_size(input(&mut bytes))!=3||bytes[3]!=120u8{return 2;}
    let echoed=write_some(&bytes[0..3]);
    match echoed{Write::Written(n)=>{if n!=3{return 3;}},Write::Error(e)=>{return 4;},}
    if read_size(input(&mut bytes))!=-1{return 5;}
    let message=b"e\x00\xff";
    let logged=write_stderr(&message);
    match logged{Write::Written(n)=>{if n!=3{return 6;}},Write::Error(e)=>{if e>0{return 74;}return 7;},}
    return 42;
}
''', encoding="ascii")
    payload = b"\xff\x00\r"
    rows = []

    def observe(name, command, environment):
        completed = subprocess.run(command, cwd=evidence, input=payload, capture_output=True,
                                   timeout=timeout, env=environment)
        require((completed.returncode, completed.stdout, completed.stderr) == (42, payload, b"e\x00\xff"),
                name + ": binary streams did not match")
        rows.append(record(evidence, name, command, completed))
        reader, writer = os.pipe()
        os.close(reader)
        try:
            closed = subprocess.run(command, cwd=evidence, input=payload, stdout=subprocess.PIPE,
                                    stderr=writer, timeout=timeout, env=environment)
        finally:
            os.close(writer)
        require((closed.returncode, closed.stdout) == (74, payload), name + ": closed stderr did not match")
        closed.stderr = b""
        rows.append(record(evidence, name + "-closed", command, closed))

    reference_command = [str(reference), "run", str(source), "--edition=typed-preview", "--entry-mode=process"]
    observe("reference", reference_command, None)
    command = driver.compiler_command(compiler, source, driver.host_target())
    rejected = run(command, evidence, timeout)
    check_source_rejection("binary I/O in result entry mode", rejected, source)
    require(rejected.stdout == b"", "binary I/O in result mode emitted LLVM")
    for profile in ("dev", "release"):
        driver.build(compiler, source, clang, runtime, evidence / profile, profile,
                     timeout, evidence / (profile + "-build"), entry_mode="process")
    source.unlink()
    for profile in ("dev", "release"):
        moved = evidence / ("moved-" + profile)
        (evidence / profile).rename(moved)
        observe(profile, [str(moved)], {})
    return rows


def verify_environment(compiler: Path, clang: Path, runtime: Path, reference: Path,
                       output: Path, timeout: int) -> list[dict]:
    evidence = output / "environment"
    evidence.mkdir()
    source = evidence / "main.ox"
    source.write_text(r'''
use std::env::read_variable as read;
use std::io::ReadSomeStatus;
fn status(value:ReadSomeStatus,tag:i32,payload:i32)->bool{
    match value{
        ReadSomeStatus::Data(count)=>{return tag==0&&count==payload;},
        ReadSomeStatus::Eof=>{return tag==1;},
        ReadSomeStatus::Error(code)=>{return tag==2&&code==payload;},
    }
}
fn main()->i32{
    let value=b"OXID_SCALAR_TEST_VALUE";
    let empty=b"OXID_SCALAR_TEST_EMPTY";
    let missing=b"OXID_SCALAR_TEST_MISSING";
    let invalid=b"invalid=name";
    let mut output=b"______";
    if !status(read(&value,&mut output[1..4]),2,34){return 1;}
    if !status(read(&missing,&mut output),1,0){return 2;}
    if !status(read(&invalid,&mut output),2,22){return 3;}
    if !status(read(&empty,&mut output),0,0){return 4;}
    for index in 0..6{if output[index]!=95u8{return 5;}}
    if !status(read(&value,&mut output[1..5]),0,4){return 6;}
    let expected=b"_z\xe9\x9b\xaa_";
    for index in 0..6{if output[index]!=expected[index]{return 7;}}
    return 42;
}
''', encoding="ascii")
    rows = []
    environment = {b"OXID_SCALAR_TEST_VALUE": b"z\xe9\x9b\xaa", b"OXID_SCALAR_TEST_EMPTY": b""}

    def observe(name, command):
        result = subprocess.run(command, cwd=evidence, env=environment, stdin=subprocess.DEVNULL,
                                capture_output=True, timeout=timeout)
        rows.append(record(evidence, name, command, result))
        require((result.returncode, result.stdout, result.stderr) == (42, b"", b""),
                name + ": inherited environment bytes or status differ")

    reference_command = [str(reference), "run", str(source), "--edition=typed-preview", "--entry-mode=process"]
    observe("reference", reference_command)
    command = driver.compiler_command(compiler, source, driver.host_target())
    check_source_rejection("environment reads in result entry mode", run(command, evidence, timeout), source)
    for profile in ("dev", "release"):
        driver.build(compiler, source, clang, runtime, evidence / profile, profile, timeout,
                     evidence / (profile + "-build"), entry_mode="process")
    source.unlink()
    for profile in ("dev", "release"):
        relocated = evidence / ("relocated-" + profile)
        (evidence / profile).rename(relocated)
        observe(profile, [str(relocated)])
    return rows


def verify_file_reads(compiler: Path, clang: Path, runtime: Path, reference: Path,
                      output: Path, timeout: int) -> list[dict]:
    evidence = output / "file-reads"
    evidence.mkdir()
    payload = evidence / "input.bin"
    content = b"\xff\x00\r"
    payload.write_bytes(content)
    pipe = evidence / "named-pipe"
    (evidence / "directory").mkdir()
    source = evidence / "main.ox"
    source.write_text(r'''
use std::fs::File;
use std::fs::OpenResult;
use std::fs::FileStatus;
use std::fs::open_read;
use std::fs::open_regular_read as open_file;
use std::fs::read_some as file_read;
use std::fs::close;
use std::io::ReadSomeStatus;
fn count(file:&mut File,bytes:&mut [u8])->i32{
    let status=file_read(&mut *file,&mut *bytes);
    match status{
        ReadSomeStatus::Data(n)=>{return n;},
        ReadSomeStatus::Eof=>{return -1;},
        ReadSomeStatus::Error(e)=>{return -e;},
    }
}
fn inspect(file:&mut File)->i32{
    let mut buffer=b"xxxx";
    if count(&mut *file,&mut buffer[0..0])!=0{return 1;}
    if count(&mut *file,&mut buffer)!=3{return 2;}
    if buffer[0]!=255u8||buffer[1]!=0u8||buffer[2]!=13u8||buffer[3]!=120u8{return 3;}
    if count(&mut *file,&mut buffer)!=-1{return 4;}
    let closed=close(&mut *file);
    match closed{FileStatus::Ok=>{},FileStatus::Error(e)=>{return 5;},}
    if count(&mut *file,&mut buffer)!=-9{return 6;}
    return 42;
}
fn open_path(path:&[u8],regular:bool)->OpenResult{
    if regular{return open_file(&*path);}
    return open_read(&*path);
}
fn errno_for(path:&[u8],regular:bool)->i32{
    let opened=open_path(&*path,regular);
    match opened{
        OpenResult::Opened(file)=>{return 0;},OpenResult::Error(e)=>{return e;},
        OpenResult::MemoryLimit=>{return -1;},OpenResult::AllocationFailed=>{return -2;},
    }
}
fn main()->i32{
    let path=b"input.bin";
    let missing=b"missing.bin";
    let invalid=b"bad\x00path";
    let pipe=b"named-pipe";
    let directory=b"directory";
    if errno_for(&missing,false)!=2||errno_for(&invalid,false)!=22{return 7;}
    if errno_for(&missing,true)!=2||errno_for(&directory,true)!=21||errno_for(&pipe,true)!=22{return 11;}
    for attempt in 0..16{open_read(&path);}
    let opened=open_file(&path);
    match opened{
        OpenResult::Opened(file)=>{let mut handle=file;return inspect(&mut handle);},
        OpenResult::Error(e)=>{return 8;},
        OpenResult::MemoryLimit=>{return 9;},OpenResult::AllocationFailed=>{return 10;},
    }
}
''', encoding="ascii")
    rows = []
    builds = []

    def observe(name, command, mode, clear_env):
        executed = run(command, evidence, timeout, clear_environment=clear_env)
        rows.append(record(evidence, name, command, executed))
        expected = (42, b"", b"") if mode == "process" else (0, b"42\n", b"")
        require((executed.returncode, executed.stdout, executed.stderr) == expected,
                name + ": file behavior did not match")
        require(payload.read_bytes() == content, name + ": reading modified the file")

    os.mkfifo(pipe)
    try:
        command = driver.compiler_command(compiler, pipe, driver.host_target())
        refused = run(command, evidence, min(timeout, 5))
        require((refused.returncode, refused.stdout, refused.stderr) == (66, b"", INPUT_ERROR),
                "compiler source input must refuse a named pipe without waiting for a writer")
        rows.append(record(evidence, "reject-pipe-source", command, refused))

        for mode in ("result", "process"):
            command = [str(reference), "run", str(source), "--edition=typed-preview", f"--entry-mode={mode}"]
            observe(f"{mode}-reference", command, mode, False)
            for profile in ("dev", "release"):
                name = f"{mode}-{profile}"
                driver.build(compiler, source, clang, runtime, evidence / name, profile,
                             timeout, evidence / (name + "-build"), entry_mode=mode)
                builds.append((mode, name))
        source.unlink()
        for mode, name in builds:
            moved = evidence / ("moved-" + name)
            (evidence / name).rename(moved)
            observe(name, [str(moved)], mode, True)
    finally:
        pipe.unlink()
    return rows


def verify_file_writes(compiler: Path, clang: Path, runtime: Path, reference: Path,
                       output: Path, timeout: int) -> list[dict]:
    evidence = output / "file-writes"
    evidence.mkdir()
    payload = evidence / "output.bin"
    exclusive = evidence / "exclusive.bin"
    source = evidence / "main.ox"
    source.write_text(r'''
use std::fs::OpenResult;
use std::fs::FileStatus;
use std::fs::create;
use std::fs::create_new;
use std::fs::open_append;
use std::fs::open_read;
use std::fs::write_some;
use std::fs::read_some;
use std::fs::sync_all;
use std::fs::seek_absolute;
use std::io::WriteSomeStatus;
use std::io::ReadSomeStatus;
fn success(status:FileStatus)->bool{
    match status{FileStatus::Ok=>{return true;},FileStatus::Error(e)=>{return false;},}
}
fn writer(path:&[u8],mode:i32)->OpenResult{
    if mode==1{return open_append(&*path);}
    if mode==2{return create_new(&*path);}
    return create(&*path);
}
fn save(path:&[u8],bytes:&[u8],mode:i32)->bool{
    let opened=writer(&*path,mode);
    match opened{
        OpenResult::Opened(file)=>{
            let mut handle=file;
            if !success(seek_absolute(&mut handle,0i64)){return false;}
            let written=write_some(&mut handle,&*bytes);
            match written{
                WriteSomeStatus::Written(n)=>{if n!=bytes.len(){return false;}},
                WriteSomeStatus::Error(e)=>{return false;},
            }
            return success(sync_all(&mut handle));
        },
        OpenResult::Error(e)=>{return false;},
        OpenResult::MemoryLimit=>{return false;},OpenResult::AllocationFailed=>{return false;},
    }
}
fn verify_file(path:&[u8])->i32{
    let opened=open_read(&*path);
    match opened{
        OpenResult::Opened(file)=>{
            let mut handle=file;
            let invalid=seek_absolute(&mut handle,-1i64);
            match invalid{FileStatus::Ok=>{return 4;},FileStatus::Error(e)=>{if e!=22{return 5;}},}
            if !success(seek_absolute(&mut handle,1i64)){return 6;}
            let mut tail=b"xxxx";
            let read=read_some(&mut handle,&mut tail);
            match read{
                ReadSomeStatus::Data(n)=>{
                    if n==2&&tail[0]==0u8&&tail[1]==13u8&&tail[2]==120u8{return 42;}
                    return 7;
                },
                ReadSomeStatus::Eof=>{return 8;},ReadSomeStatus::Error(e)=>{return 9;},
            }
        },
        OpenResult::Error(e)=>{return 10;},
        OpenResult::MemoryLimit=>{return 11;},OpenResult::AllocationFailed=>{return 12;},
    }
}
fn main()->i32{
    let path=b"output.bin";
    let beginning=b"\xff\x00";
    let suffix=b"\r";
    if !save(&path,&beginning,0){return 1;}
    if !save(&path,&suffix,1){return 2;}
    let new_path=b"exclusive.bin";
    if !save(&new_path,&beginning,2){return 13;}
    let duplicate=create_new(&new_path);
    match duplicate{
        OpenResult::Error(e)=>{if e!=17{return 14;}},
        OpenResult::Opened(file)=>{return 14;},
        OpenResult::MemoryLimit=>{return 14;},OpenResult::AllocationFailed=>{return 14;},
    }
    let invalid_path=b"output.bin\x00";
    let bad_open=create(&invalid_path);
    match bad_open{
        OpenResult::Error(e)=>{if e!=22{return 3;}},
        OpenResult::Opened(file)=>{return 3;},
        OpenResult::MemoryLimit=>{return 3;},OpenResult::AllocationFailed=>{return 3;},
    }
    return verify_file(&path);
}
''', encoding="ascii")
    rows = []
    builds = []

    def observe(name, command, mode, clear_env):
        payload.write_bytes(b"older contents")
        executed = run(command, evidence, timeout, clear_environment=clear_env)
        rows.append(record(evidence, name, command, executed))
        expected = (42, b"", b"") if mode == "process" else (0, b"42\n", b"")
        require((executed.returncode, executed.stdout, executed.stderr) == expected,
                name + ": file operations did not match")
        require(payload.read_bytes() == b"\xff\x00\r", name + ": written bytes did not match")
        require(exclusive.read_bytes() == b"\xff\x00", name + ": exclusive creation changed the data")
        exclusive.unlink()

    for mode in ("result", "process"):
        command = [str(reference), "run", str(source), "--edition=typed-preview", f"--entry-mode={mode}"]
        observe(f"{mode}-reference", command, mode, False)
        for profile in ("dev", "release"):
            name = f"{mode}-{profile}"
            driver.build(compiler, source, clang, runtime, evidence / name, profile,
                         timeout, evidence / (name + "-build"), entry_mode=mode)
            builds.append((mode, name))
    source.unlink()
    for mode, name in builds:
        moved = evidence / ("moved-" + name)
        (evidence / name).rename(moved)
        observe(name, [str(moved)], mode, True)
    return rows


def verify_time(compiler: Path, clang: Path, runtime: Path, reference: Path,
                output: Path, timeout: int) -> list[dict]:
    evidence = output / "time"
    evidence.mkdir()
    source = evidence / "clock.ox"
    source.write_text("""use std::time::monotonic_millis as clock;
use std::time::unix_millis;
use std::time::sleep_millis as pause;
fn main() -> i64 {
    if pause(-1) || !pause(0) { return -1i64; }
    let start = clock();
    if start < 0i64 || !pause(40) { return -2i64; }
    let end = clock();
    if end < start || end - start < 40i64 { return -3i64; }
    return unix_millis();
}
""", encoding="utf-8")
    rows = []

    def observe(name, command, clear_environment):
        before = time.time_ns() // 1_000_000
        result = run(command, evidence, timeout, clear_environment=clear_environment)
        after = time.time_ns() // 1_000_000
        require(result.returncode == 0 and not result.stderr and result.stdout.strip().isdigit(),
                name + ": invalid clock or sleep result")
        observed = int(result.stdout)
        require(before <= observed <= after, name + ": Unix timestamp did not match the host clock")
        rows.append({**record(evidence, name, command, result), "unix_millis": observed,
                     "observed_between": [before, after]})

    observe("reference", [str(reference), "run", str(source), "--edition=typed-preview",
                          "--entry-mode=result"], False)
    binaries = []
    for profile in ("dev", "release"):
        binary = evidence / ("time-" + profile)
        driver.build(compiler, source, clang, runtime, binary, profile, timeout,
                     evidence / (profile + "-build"))
        binaries.append((profile, binary))
    source.rename(evidence / "retained-clock.ox")
    for profile, binary in binaries:
        observe(profile, [str(binary)], True)

    for name, imports, expression in (
        ("wrong-argument", "sleep_millis", "if sleep_millis(true) { return 0; }"),
        ("extra-argument", "unix_millis", "let unexpected = unix_millis(1);"),
    ):
        rejected = evidence / (name + ".ox")
        rejected.write_text(f"use std::time::{imports}; fn main() -> i32 {{ {expression} return 1; }}",
                            encoding="utf-8")
        command = driver.compiler_command(compiler, rejected, driver.host_target())
        result = run(command, evidence, timeout)
        check_source_rejection(name, result, rejected)
        rows.append(record(evidence, name, command, result))
    return rows



def verify_system_random(compiler: Path, clang: Path, runtime: Path, reference: Path,
                         output: Path, timeout: int) -> list[dict]:
    evidence = output / "random"
    sources = evidence / "sources"
    sources.mkdir(parents=True)
    source = sources / "word.ox"
    source.write_text("use std::random::try_u32 as draw; fn main() -> i64 { return draw(); }\n")
    rows = []

    def observe(name, command):
        result = run(command, evidence, timeout)
        require(result.returncode == 0 and not result.stderr
                and re.fullmatch(rb"[0-9]+\n", result.stdout) is not None
                and int(result.stdout) < 2**32, name + ": invalid system random word")
        rows.append(record(evidence, name, command, result))

    observe("reference", [str(reference), "run", str(source), "--edition=typed-preview",
                          "--entry-mode=result"])
    for profile in ("dev", "release"):
        driver.build(compiler, source, clang, runtime, evidence / profile, profile, timeout,
                     evidence / (profile + "-build"))
    sources.rename(evidence / "retained-sources")
    for profile in ("dev", "release"):
        observe(profile, [str(evidence / profile)])

    for name, declaration, expression in (
        ("extra-argument", "use std::random::try_u32;", "try_u32(1)"),
        ("unknown-member", "use std::random::unavailable;", "0i64"),
    ):
        rejected = evidence / (name + ".ox")
        rejected.write_text(f"{declaration} fn main() -> i64 {{ return {expression}; }}\n")
        command = driver.compiler_command(compiler, rejected, driver.host_target())
        result = run(command, evidence, timeout)
        check_source_rejection(name, result, rejected)
        rows.append(record(evidence, name, command, result))
    return rows


def verify_termination(compiler: Path, clang: Path, runtime: Path, reference: Path,
                       output: Path, timeout: int) -> list[dict]:
    evidence = output / "termination"
    evidence.mkdir()
    source = evidence / "process.ox"
    source.write_text("""use std::process::enable_termination_notifications;
use std::process::termination_requested;
use std::process::wait_for_termination;
use std::process::wait_for_stdin as input_ready;
use std::io::read_some;
use std::io::ReadSomeStatus;
use std::io::write_some;
use std::io::WriteSomeStatus;
fn notify(bytes: &[u8]) -> bool {
    let written = write_some(&*bytes);
    match written {
        WriteSomeStatus::Written(count) => { return count == 1; },
        WriteSomeStatus::Error(code) => { return false; },
    }
}
fn main() -> i32 {
    if input_ready(0) || wait_for_termination(0) || termination_requested() { return 81; }
    if !enable_termination_notifications() || input_ready(-1) || wait_for_termination(-1) { return 82; }
    let ready = b"R";
    if !notify(&ready) { return 83; }
    if !input_ready(15000) {
        if termination_requested() { return 44; }
        return 84;
    }
    let mut input = b".";
    let read = read_some(&mut input);
    match read {
        ReadSomeStatus::Data(count) => {
            if count != 1 { return 85; }
            if input[0] == 71u8 { return 42; }
            let waiting = b"S";
            if input[0] == 84u8 && notify(&waiting) && wait_for_termination(15000)
                && termination_requested() { return 45; }
            return 86;
        },
        ReadSomeStatus::Eof => { return 43; },
        ReadSomeStatus::Error(code) => { return 87; },
    }
}
""", encoding="utf-8")
    rows = []

    def observe(label, command, native):
        for case, status in (("data", 42), ("eof", 43), ("readiness-cancel", 44), ("wait-cancel", 45)):
            with subprocess.Popen(command, cwd=evidence, env={} if native else None,
                                  stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE) as child:
                markers = bytearray()

                def marker(value):
                    with selectors.DefaultSelector() as selector:
                        selector.register(child.stdout, selectors.EVENT_READ)
                        require(selector.select(20), label + ": process did not reach its wait")
                        data = os.read(child.stdout.fileno(), 1)
                    require(data == value, label + ": unexpected process marker")
                    markers.extend(data)

                try:
                    marker(b"R")
                    if case == "data":
                        child.stdin.write(b"G")
                        child.stdin.flush()
                    elif case == "eof":
                        child.stdin.close()
                        child.stdin = None
                    elif case == "readiness-cancel":
                        child.send_signal(signal.SIGTERM)
                    else:
                        child.stdin.write(b"T")
                        child.stdin.flush()
                        marker(b"S")
                        child.send_signal(signal.SIGINT)
                    child.wait(timeout=20)
                    stdout, stderr = child.communicate(timeout=20)
                    result = subprocess.CompletedProcess(command, child.returncode, bytes(markers) + stdout, stderr)
                    rows.append(record(evidence, label + "-" + case, command, result))
                    require(child.returncode == status and not stdout and not stderr,
                            label + "-" + case + ": wrong process status or output")
                finally:
                    if child.poll() is None:
                        child.kill()
                        child.communicate()

    observe("reference", [str(reference), "run", str(source), "--edition=typed-preview",
                          "--entry-mode=process"], False)
    programs = []
    for profile in ("dev", "release"):
        binary = evidence / profile
        driver.build(compiler, source, clang, runtime, binary, profile, timeout,
                     evidence / (profile + "-build"), entry_mode="process")
        programs.append((profile, binary))
    source.rename(evidence / "retained-process.ox")
    for profile, binary in programs:
        observe(profile, [str(binary)], True)

    rejected = evidence / "result-mode.ox"
    rejected.write_text("use std::process::wait_for_stdin; fn main() -> i32 { return 42; }\n",
                        encoding="utf-8")
    command = driver.compiler_command(compiler, rejected, driver.host_target())
    result = run(command, evidence, timeout)
    check_source_rejection("termination import outside process entry", result, rejected)
    rows.append(record(evidence, "result-mode", command, result))
    return rows


def verify_kit_locks(installed_driver, compiler: Path, clang: Path, evidence: Path,
                     environment: dict[str, str], timeout: int, mixed: Path, counts: Path, refuse) -> dict:
    # These are the exact files produced by oxid lock --offline for the two
    # projects. The installed kit verifies them without the reference frontend.
    fixtures = ROOT / "tests"
    receipts = {}
    for name, origin, status in (("mixed", mixed, 42), ("byte-count", counts, 0)):
        project = evidence / ("locked-" + name)
        shutil.copytree(origin, project)
        lock = project / "oxid.lock"
        original = (fixtures / (name + ".oxid-lock")).read_bytes()
        lock.write_bytes(original)
        command = [sys.executable, "-I", "-B", installed_driver.__file__,
                   "--compiler", str(compiler), "--clang", str(clang),
                   "--project", str(project), "--locked", str(evidence / (name + "-program"))]
        if name == "byte-count":
            command.extend(["--test", "counts"])
        else:
            # Only dependency sources, not the root program, are locked.
            with (project / "src/main.ox").open("ab") as stream:
                stream.write(b"\n")
        linked = installed_driver.invoke(command, timeout, project, environment=environment)
        require(linked.returncode == 0 and not linked.stderr, name + ": locked build failed: "
                + repr(linked.stderr))
        receipt = json.loads(linked.stdout)
        require(receipt["inputs"]["oxid.lock"] == hashlib.sha256(original).hexdigest()
                and lock.read_bytes() == original, "locked build changed its inputs")
        observed = run([receipt["output"]], evidence, timeout)
        require((observed.returncode, observed.stdout, observed.stderr) == (status, b"", b""),
                "locked executable used the wrong entry")
        receipts[name] = receipt

    refuse("lock-required", mixed, "--locked requires oxid.lock", locked=True)
    original = (fixtures / "mixed.oxid-lock").read_bytes()
    for key, name, data in (
        ("locked-root-manifest", "oxid.toml", b"\n"),
        ("locked-library-manifest", "packages/report/oxid.toml", b"\n"),
        ("locked-library-entry", "packages/counts/src/lib.ox", b"\n"),
        ("locked-nested-source", "packages/counts/src/api/raw.ox", b"\n"),
        ("locked-unlisted-source", "packages/counts/src/unused.ox", b""),
        ("locked-trailing-data", "oxid.lock", b"# unexpected\n"),
        ("locked-edge", "oxid.lock", original.replace(b'alias = "counts"', b'alias = "unused"', 1)),
        ("locked-link", "oxid.lock", None),
    ):
        project = evidence / ("invalid-" + key)
        shutil.copytree(mixed, project)
        lock = project / "oxid.lock"
        if data is None:
            lock.symlink_to(fixtures / "mixed.oxid-lock")
        elif key == "locked-edge":
            lock.write_bytes(data)
        else:
            lock.write_bytes(original)
            with (project / name).open("ab") as stream:
                stream.write(data)
        before = lock.read_bytes()
        refuse(key, project, None if data is None else "oxid.lock does not match")
        require(before == lock.read_bytes(), "rejected lock was changed")
    return receipts


def verify_kit_projects(installed_driver, compiler: Path, clang: Path, evidence: Path,
                        environment: dict[str, str], timeout: int) -> dict:
    sys.path.insert(0, str(ROOT.parents[1] / "scripts"))
    try:
        import verify_owned_enum_app as frames
        import verify_typed_package_app as counts
    finally:
        sys.path.pop(0)

    evidence.mkdir()
    result = {"projects": {}, "declared_tests": {}, "rejections": []}
    for name, test, origin, cases in (
        ("byte-count", "counts", counts.APPLICATION,
         [(key, data, 0, counts.expected(data)) for key, data in counts.CASES]),
        ("frame-filter", "codec", frames.APPLICATION,
         [(key, data, *frames.expected(data)) for key, data in frames.CASES]),
    ):
        root = evidence / name
        root.mkdir()
        source = root / "input"
        shutil.copytree(origin, source, ignore=shutil.ignore_patterns(".oxid", "oxid.lock"))
        builds = {}
        for profile in ("dev", "release"):
            program = root / profile
            command = [sys.executable, "-I", "-B", installed_driver.__file__, "--project",
                       str(source), str(program), "--compiler", str(compiler), "--clang", str(clang),
                       "--evidence", str(root / (profile + "-build"))]
            if profile == "release":
                command.extend(["--profile", "release"])
            linked = installed_driver.invoke(command, timeout, root, environment=environment)
            record(root, profile + "-project", command, linked)
            require(linked.returncode == 0 and not linked.stderr, name + ": project build failed: "
                    + repr(linked.stderr))
            receipt = json.loads(linked.stdout)
            require(receipt["profile"] == profile and receipt["entry_mode"] == "process"
                    and len(receipt["inputs"]) == 6 and len(receipt["dependencies"]) == 2
                    and all(hashlib.sha256((source / path).read_bytes()).hexdigest() == digest
                            for path, digest in receipt["inputs"].items()),
                    name + ": project inputs or build settings changed")
            builds[profile] = receipt

            test_program = root / (profile + "-test")
            command = [sys.executable, "-I", "-B", installed_driver.__file__, "--project",
                       str(source), str(test_program), "--compiler", str(compiler), "--clang", str(clang),
                       "--profile", profile, "--test", test]
            linked = installed_driver.invoke(command, timeout, root, environment=environment)
            record(root, profile + "-test-project", command, linked)
            require(linked.returncode == 0 and not linked.stderr,
                    name + ": named test build failed: " + repr(linked.stderr))
            test_receipt = json.loads(linked.stdout)
            expected = receipt["inputs"].copy()
            del expected["src/main.ox"]
            selected = f"tests/{test}.ox"
            expected[selected] = hashlib.sha256((source / selected).read_bytes()).hexdigest()
            require(test_receipt["test"] == test and test_receipt["inputs"] == expected
                    and test_receipt["profile"] == profile
                    and test_receipt["dependencies"] == receipt["dependencies"],
                    name + ": test executable used the wrong inputs")
            result["declared_tests"].setdefault(name, {})[profile] = test_receipt
        require(builds["dev"]["module_sha256"] == builds["release"]["module_sha256"],
                name + ": profile selection changed the frontend output")
        source.rename(root / "retained")
        for profile, receipt in builds.items():
            run_dir = root / (profile + "-deployed")
            run_dir.mkdir()
            test_program = run_dir / (name + "-test")
            (root / (profile + "-test")).rename(test_program)
            test_receipt = result["declared_tests"][name][profile]
            test_receipt["output"] = str(test_program)
            outcome = run([str(test_program)], run_dir, timeout)
            require((outcome.returncode, outcome.stdout, outcome.stderr) == (0, b"", b""),
                    name + ": installed test failed")
            test_receipt["run"] = record(run_dir, "test", [str(test_program)], outcome)
            binary = run_dir / name
            (root / profile).rename(binary)
            require(hashlib.sha256(binary.read_bytes()).hexdigest() == receipt["sha256"],
                    name + ": installed program changed")
            receipt["output"] = str(binary)
            receipt["cases"] = []
            for key, payload, status, expected in cases:
                command = [str(binary)]
                observed = subprocess.run(command, input=payload, capture_output=True, env={},
                                          timeout=timeout, cwd=run_dir)
                require((observed.returncode, observed.stdout, observed.stderr) == (status, expected, b""),
                        f"{name} {profile} {key}: output differs from the byte oracle")
                receipt["cases"].append({"name": key, **record(run_dir, key, command, observed)})
        result["projects"][name] = builds

    valid = evidence / "byte-count/retained"
    original = (valid / "oxid.toml").read_text()
    single = evidence / "single"
    (single / "src").mkdir(parents=True)
    (single / "oxid.toml").write_text(original.split("[dependencies]")[0], encoding="ascii")
    (single / "src/main.ox").write_text("fn main()->i32{return 42;}", encoding="ascii")
    result["single"] = installed_driver.build_project(
        compiler, single, clang, installed_driver.DEFAULT_RUNTIME, evidence / "standalone",
        timeout=timeout, linker_environment=environment)
    single.rename(evidence / "single-retained")
    sample = run([result["single"]["output"]], evidence, timeout)
    require((sample.returncode, sample.stdout, sample.stderr) == (42, b"", b""),
            "single-source process application failed")
    modules = evidence / "nested"
    (modules / "src/math").mkdir(parents=True)
    base = original.split("[dependencies]")[0]
    (modules / "oxid.toml").write_text(base, encoding="ascii")
    (modules / "src/main.ox").write_text("mod math;fn main()->i32{return crate::math::answer();}")
    (modules / "src/math.ox").write_text(
        "mod inner;pub fn answer()->i32{return crate::math::inner::value();}")
    leaf = modules / "src/math/inner.ox"
    leaf.write_text("pub fn value()->i32{return 42;}")
    result["modules"] = {}
    for profile in ("dev", "release"):
        deployed = evidence / ("nested-" + profile)
        receipt = installed_driver.build_project(
            compiler, modules, clang, installed_driver.DEFAULT_RUNTIME, deployed, profile, timeout,
            linker_environment=environment)
        require(receipt["inputs"] == {
            name: hashlib.sha256((modules / name).read_bytes()).hexdigest()
            for name in ("oxid.toml", "src/main.ox", "src/math.ox", "src/math/inner.ox")
        }, "incorrect project module hashes")
        result["modules"][profile] = receipt
    modules.rename(evidence / "nested-retained")
    for receipt in result["modules"].values():
        sample = run([receipt["output"]], evidence, timeout)
        require((sample.returncode, sample.stdout, sample.stderr) == (42, b"", b""),
                "standalone nested project failed")

    mixed = evidence / "mixed"
    shutil.copytree(valid, mixed)
    (mixed / "oxid.toml").write_text(original.split("[tests]")[0])
    api = "packages/report/src/api.ox"
    counts_api = "packages/counts/src/api.ox"
    mixed_sources = {
        "src/main.ox": "mod ui;fn offset()->i32{return 2;}fn main()->i32{return crate::ui::value();}",
        "src/ui.ox": ("use crate::report::api::subtotal;"
                      "pub fn value()->i32{return crate::offset()+subtotal();}"),
        "packages/report/src/lib.ox": "pub mod api;fn offset()->i32{return 3;}",
        api: ("use crate::counts::api::value;"
              "pub fn subtotal()->i32{return crate::offset()+value();}"),
        "packages/counts/src/lib.ox": "pub mod api;fn offset()->i32{return 4;}",
        counts_api: ("mod raw;pub fn value()->i32{return crate::offset()+crate::api::raw::read();}"),
        "packages/counts/src/api/raw.ox": "pub fn read()->i32{return 33;}",
    }
    for path, source in mixed_sources.items():
        (mixed / path).parent.mkdir(parents=True, exist_ok=True)
        (mixed / path).write_text(source, encoding="ascii")
    result["mixed"] = {}
    for profile in ("dev", "release"):
        receipt = installed_driver.build_project(
            compiler, mixed, clang, installed_driver.DEFAULT_RUNTIME, evidence / ("mixed-" + profile),
            profile, timeout, linker_environment=environment)
        require(receipt["dependencies"] == {"report": ["counts"], "counts": []}
                and receipt["inputs"] == {
                    name: hashlib.sha256((mixed / name).read_bytes()).hexdigest()
                    for name in (*mixed_sources, "oxid.toml", "packages/report/oxid.toml",
                                 "packages/counts/oxid.toml")
                }, "incorrect project dependencies or module hashes")
        result["mixed"][profile] = receipt
    retained = evidence / "mixed-retained"
    mixed.rename(retained)
    for receipt in result["mixed"].values():
        sample = run([receipt["output"]], evidence, timeout)
        require((sample.returncode, sample.stdout, sample.stderr) == (42, b"", b""),
                "standalone project resolved a module in the wrong package")

    tests = evidence / "declared"
    (tests / "tests").mkdir(parents=True)
    (tests / "oxid.toml").write_text(base + '\n[tests]\nsmoke = "tests/check.ox"\n')
    (tests / "tests/check.ox").write_text("mod helper;fn main()->i32{return crate::helper::code();}")
    result["test_status"] = []
    for value, expected in ((7, 7), (256, 1)):
        (tests / "tests/helper.ox").write_text(f"pub fn code()->i32{{return {value};}}")
        receipt = installed_driver.build_project(
            compiler, tests, clang, installed_driver.DEFAULT_RUNTIME, evidence / f"check-{value}",
            timeout=timeout, linker_environment=environment, test_name="smoke")
        observed = run([receipt["output"]], evidence, timeout)
        require(observed.returncode == expected and not observed.stdout
                and (not observed.stderr if value == 7 else b"status in 0..255" in observed.stderr),
                "a failing named test did not report its status")
        result["test_status"].append({"value": value, "exit_code": observed.returncode})

    def refuse(key, root, expected, test_name=None, locked=False):
        program = root / "rejected"
        try:
            installed_driver.build_project(compiler, root, clang, installed_driver.DEFAULT_RUNTIME,
                                           program, timeout=timeout, linker_environment=environment,
                                           test_name=test_name, locked=locked)
        except (OSError, installed_driver.BuildError) as error:
            if expected is not None:
                require(expected in str(error), key + ": wrong project diagnostic: " + str(error))
        else:
            raise RuntimeError(key + ": invalid project accepted")
        require(not os.path.lexists(program), key + ": rejected project published a program")
        result["rejections"].append(key)

    result["locked"] = verify_kit_locks(installed_driver, compiler, clang, evidence, environment,
                                        timeout, retained, valid, refuse)

    refuse("missing-test", tests, "test name declared", "unknown")
    for key, entry in (
        ("parent-test", '"tests/../check.ox"'),
        ("absolute-test", '"/tests/check.ox"'),
        ("application-test", '"src/main.ox"'),
        ("compile-error-test", '{ path = "tests/check.ox", compile-error = "E0310" }'),
    ):
        (tests / "oxid.toml").write_text(base + f'\n[tests]\nsmoke = {entry}\n')
        refuse(key, tests, "expected a test source", "smoke")
    (tests / "oxid.toml").write_text(base + '\n[tests]\nsmoke = "tests/check.ox"\n')
    (tests / "tests/helper.ox").write_text("pub fn code()->i32{return true;}")
    refuse("test-module-error", tests, "tests/helper.ox:", "smoke")
    (tests / "tests/check.ox").unlink()
    (tests / "tests/check.ox").symlink_to(valid / "tests/counts.ox")
    refuse("test-symlink", tests, None, "smoke")

    for key, filename, content, expected in (
        ("mixed-undeclared", "packages/report/oxid.toml",
         (retained / "packages/report/oxid.toml").read_text().split("[dependencies]")[0], api + ":"),
        ("mixed-app-private", api, "pub fn subtotal()->i32{return crate::ui::value();}", api + ":"),
        ("mixed-private", api, "pub fn subtotal()->i32{return crate::counts::offset();}", api + ":"),
        ("mixed-hidden-module", api,
         "pub fn subtotal()->i32{return crate::counts::api::raw::read();}", api + ":"),
        ("mixed-root", counts_api, "pub fn value()->i32{return crate::main();}", counts_api + ":"),
        ("mixed-function", "src/main.ox", mixed_sources["src/main.ox"]
         + "fn report()->i32{return 0;}", "src/main.ox:"),
        ("mixed-import", "src/main.ox", "use crate::ui::value as counts;"
         + mixed_sources["src/main.ox"], "src/main.ox:"),
        ("mixed-alias", "packages/report/src/lib.ox", "mod counts;pub mod api;",
         "packages/report/src/lib.ox:"),
        ("mixed-file", "src/Counts.ox", "", "module path conflicts with a dependency"),
        ("mixed-directory", "src/counts/extra.ox", "", "module path conflicts with a dependency"),
        ("mixed-link", "packages/counts/src/api", None, "unexpected source link"),
        ("mixed-limit", "packages/counts/src/api/extra.ox", " " * SOURCE_BYTE_LIMIT, "project input too large"),
    ):
        project = evidence / ("invalid-" + key)
        shutil.copytree(retained, project)
        target = project / filename
        if content is None:
            shutil.rmtree(target)
            target.symlink_to(retained / filename)
        else:
            target.parent.mkdir(parents=True, exist_ok=True)
            target.write_text(content, encoding="ascii")
        refuse(key, project, expected)

    for key, filename, content, expected in (
        ("nested-private", "src/math/inner.ox", "fn value()->i32{return 42;}", "src/math.ox:"),
        ("nested-source", "src/math/inner.ox", "pub fn value()->i32{return false;}", "src/math/inner.ox:"),
        ("nested-link", "src/math/inner.ox", None, "unexpected source link"),
        ("nested-directory-link", "src/math", None, "unexpected source link"),
        ("heap-negative", "oxid.toml", base + '\n[execution]\npolicy="hosted"\nheap-limit=-1\n', "heap-limit"),
        ("heap-bool", "oxid.toml", base + '\n[execution]\npolicy="hosted"\nheap-limit=true\n', "heap-limit"),
        ("heap-overflow", "oxid.toml", base + '\n[execution]\npolicy="hosted"\nheap-limit=18446744073709551616\n', "heap-limit"),
        ("heap-unbound", "oxid.toml", base + '\n[execution]\nheap-limit=4096\n', "execution settings"),
    ):
        project = evidence / ("invalid-" + key)
        valid_modules = evidence / "nested-retained"
        shutil.copytree(valid_modules, project)
        target = project / filename
        if content is None:
            if target.is_dir():
                shutil.rmtree(target)
            else:
                target.unlink()
            target.symlink_to(valid_modules / filename)
        else:
            target.write_text(content, encoding="ascii")
        refuse(key, project, expected)

    heap = evidence / "heap"
    (heap / "src").mkdir(parents=True)
    (heap / "src/main.ox").write_text("""
use alloc::bytes::new;
use alloc::bytes::try_reserve;
use alloc::bytes::GrowStatus;
fn main()->i32{
    let mut buffer=new();
    let status=try_reserve(&mut buffer, 16);
    match status{
        GrowStatus::Ok=>{return 42;}, GrowStatus::MemoryLimit=>{return 41;},
        GrowStatus::CapacityOverflow=>{return 2;}, GrowStatus::AllocationFailed=>{return 3;},
    }
}
""", encoding="ascii")
    result["heap_limits"] = []
    for limit, expected in ((0, 41), (4096, 42)):
        (heap / "oxid.toml").write_text(base + f'\n[execution]\npolicy="hosted"\nheap-limit={limit}\n')
        receipt = installed_driver.build_project(compiler, heap, clang, installed_driver.DEFAULT_RUNTIME,
                                                evidence / f"heap-{limit}", timeout=timeout,
                                                linker_environment=environment)
        sample = run([receipt["output"]], evidence, timeout)
        require(receipt["heap_limit"] == limit and (sample.returncode, sample.stdout, sample.stderr)
                == (expected, b"", b""), "project heap limit was not enforced")
        result["heap_limits"].append(receipt)

    library = "packages/report/oxid.toml"
    report = "packages/report/src/lib.ox"
    totals = "packages/counts/src/lib.ox"
    for key, path, content, expected in (
        ("undeclared", library, (valid / library).read_text().split("[dependencies]")[0],
         "packages/report/src/lib.ox:"),
        ("private", totals, (valid / totals).read_text().replace("pub fn byte_count", "fn byte_count"),
         "packages/report/src/lib.ox:"),
        ("undeclared-path", totals, (valid / totals).read_text()
         + "fn illegal(t:&Totals)->i32{return crate::report::write_report(&*t);}",
         "packages/counts/src/lib.ox:"),
        ("root-isolation", totals, (valid / totals).read_text()
         + "fn illegal()->i32{return crate::main();}", "packages/counts/src/lib.ox:"),
        ("different-sibling", library, (valid / library).read_text().replace("../counts", "../other"),
         "same sibling path"),
        ("cycle", "packages/counts/oxid.toml", (valid / "packages/counts/oxid.toml").read_text()
         + '\n[dependencies]\nreport = "../report"\n', "dependency cycle"),
        ("path", "oxid.toml", original.replace('"packages/counts"', '"../counts"'), "packages directory"),
        ("alias", "oxid.toml", original.replace("counts =", '"counts;mod injected" =', 1), "invalid dependency alias"),
        ("case-fold", "oxid.toml", original.replace("[dependencies]", '[dependencies]\nCounts = "packages/other"'),
         "aliases must be distinct"),
        ("lock", "oxid.lock", "", "oxid.lock does not match"),
        ("unsupported-setting", "oxid.toml", original + '\n[execution]\nthreads=2\n', "unsupported execution settings"),
        ("link", report, None, None),
        ("directory-link", "packages/report/src", None, None),
    ):
        project = evidence / ("invalid-" + key)
        shutil.copytree(valid, project)
        target = project / path
        if content is None:
            if target.is_dir():
                shutil.rmtree(target)
            else:
                target.unlink()
            target.symlink_to(valid / path)
        else:
            target.write_text(content, encoding="ascii")
        refuse(key, project, expected)
    return result


def verify_kit_children(installed_driver, compiler: Path, clang: Path, evidence: Path,
                        environment: dict[str, str], timeout: int) -> dict:
    sys.path.insert(0, str(ROOT.parents[1] / "scripts"))
    try:
        import verify_retry
    finally:
        sys.path.pop(0)

    evidence.mkdir()
    source = evidence / "src"
    shutil.copytree(verify_retry.PROJECT / "src", source)
    builds = {}
    for profile in ("dev", "release"):
        program = evidence / profile
        runs = evidence / (profile + "-run")
        runs.mkdir()
        builds[profile] = installed_driver.build(
            compiler, source / "main.ox", clang, installed_driver.DEFAULT_RUNTIME,
            program, profile, timeout, evidence / (profile + "-build"),
            entry_mode="process", linker_environment=environment)
        program.rename(runs / "retry")
    source.rename(evidence / "retained-source")
    for profile, build in builds.items():
        runs = evidence / (profile + "-run")
        binary = runs / "retry"
        require(hashlib.sha256(binary.read_bytes()).hexdigest() == build["sha256"],
                "relocated retry program changed")
        build["output"] = str(binary)
        build["cases"] = verify_retry.exercise([binary], runs, {})

    rejected = []
    for name, content in (
        ("spawn-number", "use std::process::spawn; fn main() -> i32 { let x = spawn(1); return 0; }"),
        ("poll-shared", "use std::fs::File; use std::process::try_wait; "
                        "fn poll(f: &File) -> () { let x = try_wait(f); return; } "
                        "fn main() -> i32 { return 0; }"),
        ("terminate-without-owner", "use std::process::terminate; "
                                    "fn main() -> i32 { let x = terminate(); return 0; }"),
    ):
        invalid = evidence / (name + ".ox")
        invalid.write_text(content + "\n", encoding="ascii")
        command = installed_driver.compiler_command(compiler, invalid, installed_driver.host_target(), "process")
        result = installed_driver.invoke(command, timeout, evidence, environment={})
        check_source_rejection(name, result, invalid)
        rejected.append(record(evidence, name, command, result))
    return {"builds": builds, "rejected": rejected}


def verify_bootstrap_bundle(seed: Path, source: Path, clang: Path, evidence: Path,
                            environment: dict[str, str], expected: dict, timeout: int) -> dict:
    target = driver.host_target()
    system = "macos" if target in driver.MACOS_TARGETS else "linux"
    archive_path = evidence / f"oxid-native-{system}-{target.split('-', 1)[0]}.tar.gz"
    bundle = packager.package(seed, archive_path, source)
    require(bundle["target"] == target, "native compiler archive has the wrong target")
    manifest_name = packager.MANIFEST.as_posix()
    with tempfile.TemporaryDirectory(prefix="oxid-native-install-") as directory:
        work = Path(directory)
        repeated = packager.package(seed, work / "repeated.tar.gz", source)
        require(repeated["archive_sha256"] == bundle["archive_sha256"], "native compiler archive changed")
        installed = work / "native-kit"
        installed.mkdir()
        with tarfile.open(archive_path, "r:gz") as archive:
            members = archive.getmembers()
            expected_files = set(bundle["files"]) | {manifest_name}
            require(len(members) == len(expected_files)
                    and {member.name for member in members} == expected_files
                    and all(member.isfile() for member in members), "native compiler archive members changed")
            archive.extractall(installed, filter="data")
        manifest = json.loads((installed / manifest_name).read_bytes())
        require(manifest == {name: bundle[name] for name in ("compiler", "files", "target")},
                "native compiler archive manifest changed")
        for name, digest in manifest["files"].items():
            require(hashlib.sha256((installed / name).read_bytes()).hexdigest() == digest,
                    "native compiler archive checksum failed: " + name)

        project = installed / packager.PROJECT
        spec = importlib.util.spec_from_file_location("portable_native_build", project / "build.py")
        installed_driver = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(installed_driver)
        installed_driver.host_target = driver.host_target
        rebuilt = installed_driver.build_project(installed / manifest["compiler"], project,
            clang, installed_driver.DEFAULT_RUNTIME, work / "rebuilt", "release", timeout,
            evidence / "kit-rebuild", linker_environment=environment)
        require(rebuilt["inputs"] == expected["inputs"] and rebuilt["heap_limit"] == expected["heap_limit"],
                "unpacked compiler used different project inputs")
        require(rebuilt["module_sha256"] == expected["module_sha256"]
                and rebuilt["sha256"] == expected["sha256"], "unpacked compiler rebuilt different bytes")

        # Run the same command as a recipient of the kit, with only the linker
        # on PATH and no compiler source checkout in the working directory.
        executable = work / "rebuilt compiler"
        command = [sys.executable, "-I", str(project / "rebuild.py"), str(executable),
                   "--clang", str(clang)]
        isolated = dict(environment, OXID_LLVM_BIN=environment["PATH"])
        if "SDKROOT" in os.environ:
            isolated["SDKROOT"] = os.environ["SDKROOT"]
        checked = subprocess.run(command, cwd=work, env=isolated, timeout=timeout * 5,
                                 stdin=subprocess.DEVNULL, capture_output=True)
        (evidence / "kit-rebuild/standalone.stdout").write_bytes(checked.stdout)
        (evidence / "kit-rebuild/standalone.stderr").write_bytes(checked.stderr)
        require(checked.returncode == 0 and not checked.stderr, "offline compiler kit command failed")
        receipt = json.loads(checked.stdout)
        generations = receipt["generations"]
        require(receipt["program_result"] == 42 and receipt["target"] == target
                and len(generations) == 3 and all(
                    row["module_sha256"] == expected["module_sha256"]
                    and row["compiler_sha256"] == expected["sha256"]
                    and row["sha256"] == expected["sha256"] for row in generations)
                and hashlib.sha256(executable.read_bytes()).hexdigest() == expected["sha256"],
                "offline compiler kit command did not reproduce the expected compiler")
        projects = verify_kit_projects(installed_driver, executable, clang, evidence / "projects",
                                       isolated, timeout)
        children = None
        if system == "linux":
            children = verify_kit_children(installed_driver, executable, clang, evidence / "retry",
                                           environment, timeout)
        altered = project / "src/main.ox"
        altered.write_bytes(altered.read_bytes() + b"\n")
        command[3] = str(work / "rejected")
        failed = subprocess.run(command, cwd=work, env=isolated, timeout=timeout,
                                stdin=subprocess.DEVNULL, capture_output=True)
        require(failed.returncode == 1 and not failed.stdout and b"checksum mismatch" in failed.stderr
                and not os.path.lexists(command[3]), "modified compiler kit was not rejected")
    return {"archive": bundle, "rebuilt_sha256": rebuilt["sha256"],
            "module_sha256": rebuilt["module_sha256"], "generations": generations, "retry": children, "projects": projects}


def verify_native_rebuild(compiler: Path, clang: Path, runtime: Path,
                          output: Path, timeout: int) -> dict:
    evidence = output / "native-rebuild"
    evidence.mkdir()
    project = evidence / "compiler-project"
    source = project / "src"
    shutil.copytree(ROOT / "src", source)
    shutil.copyfile(ROOT / "oxid.toml", project / "oxid.toml")
    files = {path.relative_to(source).as_posix(): hashlib.sha256(path.read_bytes()).hexdigest()
             for path in sorted(source.rglob("*.ox"))}
    with tempfile.TemporaryDirectory(prefix="oxid-native-llvm-tools-") as directory:
        tools = Path(directory)
        llvm_bin = Path(os.environ.get("OXID_LLVM_BIN", clang.parent))
        linker_name = driver.linker_name(driver.host_target())
        linker = (llvm_bin / linker_name).resolve(strict=True)
        require(os.access(linker, os.X_OK), "LLVM linker is not executable")
        (tools / linker_name).symlink_to(linker)
        environment = {"PATH": str(tools)}
        if "LD_LIBRARY_PATH" in os.environ:
            environment["LD_LIBRARY_PATH"] = os.environ["LD_LIBRARY_PATH"]

        first = evidence / "c2"
        second = evidence / "c3"
        def generation(seed, output, proof):
            if runtime != driver.DEFAULT_RUNTIME:
                return driver.build(seed, source / "main.ox", clang, runtime, output, "release",
                                    timeout, proof, entry_mode="process", linker_environment=environment)
            result = driver.build_project(seed, project, clang, runtime, output, "release", timeout,
                                          proof, linker_environment=environment)
            require(result["inputs"] == {"oxid.toml": hashlib.sha256((ROOT / "oxid.toml").read_bytes()).hexdigest(),
                                         **{"src/" + path: digest for path, digest in files.items()}},
                    "compiler rebuild changed project inputs")
            return result

        c2 = generation(compiler, first, evidence / "c2-build")
        c3 = generation(first, second, evidence / "c3-build")
        require(c2["module_sha256"] == c3["module_sha256"] and c2["sha256"] == c3["sha256"],
                "native compiler rebuild changed the LLVM or binary")
        for name, digest in files.items():
            require(hashlib.sha256((source / name).read_bytes()).hexdigest() == digest,
                    "rebuild changed compiler source: " + name)
        kit = None
        if runtime == driver.DEFAULT_RUNTIME:
            kit = verify_bootstrap_bundle(second, source, clang, evidence, environment, c3, timeout)
        source.rename(evidence / "retained-source")

        deployed = evidence / "deployed"
        deployed.mkdir()
        probe = evidence / "main.ox"
        probe.write_text("fn main()->i32{let index=3;return 9*(index+2)-3;}\n", encoding="ascii")
        runs = []
        programs = []
        for generation, binary in (("c2", first), ("c3", second)):
            relocated = deployed / generation
            binary.rename(relocated)
            program = deployed / (generation + "-program")
            driver.build(relocated, probe, clang, runtime, program, "release", timeout,
                         evidence / (generation + "-probe"), linker_environment=environment)
            programs.append(program)
        probe.unlink()
        for program in programs:
            command = [str(program)]
            completed = run(command, deployed, timeout)
            check_native_behavior({"name": program.name, "kind": "value", "stdout": "42\n"}, completed)
            runs.append(record(evidence, program.name, command, completed))
        return {"status": "passed", "source_sha256": files, "c2": c2, "c3": c3,
                "program_runs": runs, "bootstrap_kit": kit}


def verify(args) -> dict:
    target = driver.host_target()
    cases, authenticated_sources = fixture_data.load_cases(ROOT.parents[1])
    output = args.output.resolve()
    require(not output.exists(), "evidence directory must be new")
    require(output != ROOT and ROOT not in output.parents, "evidence must be outside compiler source")
    output.mkdir(parents=True)
    deploy = output / "deployed"
    deploy.mkdir()
    compiler = deploy / "compiler"
    shutil.copy2(args.compiler.resolve(strict=True), compiler)
    require(os.access(compiler, os.X_OK), "copied compiler is not executable")
    clang = args.clang.resolve(strict=True)
    runtime = args.runtime.resolve(strict=True)
    report = {"status": "running", "self_hosting": False, "target": target, "cases": [],
              "compiler_sha256": hashlib.sha256(compiler.read_bytes()).hexdigest(),
              "runtime_sha256": hashlib.sha256(runtime.read_bytes()).hexdigest(),
              "driver_sha256": hashlib.sha256((ROOT / "build.py").read_bytes()).hexdigest(),
              "cases_sha256": hashlib.sha256((ROOT / "tests/cases.json").read_bytes()).hexdigest()}
    if runtime == driver.DEFAULT_RUNTIME:
        report["runtime_sources_sha256"] = {
            name: hashlib.sha256((ROOT.parents[1] / name).read_bytes()).hexdigest()
            for name in packager.RUNTIME_FILES
        }
    (output / "retained-inputs").mkdir()
    try:
        require(report["cases_sha256"] == fixture_data.CASES_JSON[2],
                "scalar compiler case manifest changed after admission")
        require(len({case["name"] for case in cases}) == len(cases), "duplicate case name")
        for case in cases:
            work = output / ("work-" + case["name"])
            work.mkdir()
            evidence = output / ("evidence-" + case["name"])
            evidence.mkdir()
            source = work / "main.ox"
            source_bytes = source_for(case)
            require(source_bytes == authenticated_sources[case["name"]],
                    "scalar compiler subject input changed after admission")
            source.write_bytes(source_bytes)
            (evidence / "source.ox").write_bytes(source_bytes)
            row = {"name": case["name"], "kind": case["kind"],
                   "source_sha256": hashlib.sha256(source_bytes).hexdigest(), "profiles": []}

            command = driver.compiler_command(compiler, source, target)
            compiled = run(command, work, args.timeout)
            row["compiler"] = record(evidence, "compiler", command, compiled)
            if case["kind"] == "reject":
                check_source_rejection(case["name"], compiled, source)
                rejected_destination = deploy / (case["name"] + "-rejected")
                try:
                    driver.build(compiler, source, clang, runtime, rejected_destination, "dev", args.timeout)
                except driver.BuildError:
                    pass
                else:
                    raise RuntimeError(case["name"] + ": invalid source built")
                require(not os.path.lexists(rejected_destination), "rejected source published an artifact")
            else:
                driver.module_from_result(compiled, target)
                for profile in ("dev", "release"):
                    binary = deploy / (case["name"] + "-" + profile)
                    receipt = driver.build(compiler, source, clang, runtime, binary,
                                           profile, args.timeout, evidence / profile)
                    require(receipt["module_sha256"] == hashlib.sha256(compiled.stdout).hexdigest(),
                            "repeated compilation changed LLVM bytes")
                    row["profiles"].append(receipt)

            if args.reference is not None and case["reference"]:
                reference = args.reference.resolve(strict=True)
                (work / "oxid.toml").write_text(
                    '[project]\nname="scalar-reference"\nedition="typed-preview"\nentry="main.ox"\n'
                    '[build]\nentry-mode="result"\n[execution]\npolicy="hosted"\n')
                reference_command = [str(reference), "run"]
                if case["kind"] == "runtime":
                    reference_command.append("--message-format=json")
                expected = run(reference_command, work, args.timeout, clear_environment=False)
                row["reference"] = record(evidence, "reference", reference_command, expected)
                check_reference_behavior(case, expected)

            # Preserve every generated input/cache byte by moving the whole
            # owned fixture, while making its original source path unavailable.
            retained = output / "retained-inputs" / case["name"]
            work.rename(retained)
            require(not work.exists(), "original compilation source path is still available")
            for receipt in row["profiles"]:
                native_command = [receipt["output"]]
                executed = run(native_command, deploy, args.timeout)
                receipt["source_unavailable_run"] = record(
                    evidence, "run-" + receipt["profile"], native_command, executed)
                check_native_behavior(case, executed)
            report["cases"].append(row)
        report["protocol"] = actual_protocol(compiler, clang, runtime, output, args.timeout)
        if getattr(args, "verify_rebuild", False):
            report["native_compiler_rebuild"] = verify_native_rebuild(
                compiler, clang, runtime, output, args.timeout)
        if args.reference is not None:
            report["modules"] = verify_modules(compiler, clang, runtime, args.reference.resolve(strict=True),
                                               output, args.timeout)
            report["process_entries"] = verify_process_entries(compiler, clang, runtime,
                args.reference.resolve(strict=True), output, args.timeout)
            report["argument_counts"] = verify_argument_counts(compiler, clang, runtime,
                args.reference.resolve(strict=True), output, args.timeout)
            report["argument_bytes"] = verify_argument_bytes(compiler, clang, runtime,
                args.reference.resolve(strict=True), output, args.timeout)
            report["binary_io"] = verify_binary_io(compiler, clang, runtime,
                args.reference.resolve(strict=True), output, args.timeout)
            rebuilt = output / "native-rebuild/deployed/c3" if args.verify_rebuild else compiler
            report["large_project"] = verify_large_project(rebuilt, clang, runtime, output, args.timeout)
            report["fixed_io"] = verify_fixed_io(rebuilt, clang, runtime,
                args.reference.resolve(strict=True), output, args.timeout)
            report["environment"] = verify_environment(rebuilt, clang, runtime,
                args.reference.resolve(strict=True), output, args.timeout)
            report["file_reads"] = verify_file_reads(rebuilt, clang, runtime,
                args.reference.resolve(strict=True), output, args.timeout)
            report["file_writes"] = verify_file_writes(compiler, clang, runtime,
                args.reference.resolve(strict=True), output, args.timeout)
            report["time"] = verify_time(rebuilt, clang, runtime,
                args.reference.resolve(strict=True), output, args.timeout)
            report["random"] = verify_system_random(rebuilt, clang, runtime,
                args.reference.resolve(strict=True), output, args.timeout)
            report["termination"] = verify_termination(rebuilt, clang, runtime,
                args.reference.resolve(strict=True), output, args.timeout)
        report["reference_used_only_as_offline_oracle"] = args.reference is not None
        report["status"] = "passed"
        return report
    except Exception as error:
        report.update(status="failed", error=f"{type(error).__name__}: {error}")
        raise
    finally:
        (output / "result.json").write_text(json.dumps(report, indent=2) + "\n")


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--compiler", type=Path, required=True)
    parser.add_argument("--clang", type=Path, required=True)
    parser.add_argument("--runtime", type=Path, default=driver.DEFAULT_RUNTIME)
    parser.add_argument("--reference", type=Path, required=True,
                        help="offline differential oracle; never invoked by the compiler or build driver")
    parser.add_argument("--output", type=Path, required=True)
    parser.add_argument("--verify-rebuild", action="store_true",
                        help="rebuild the native compiler twice and compare both outputs")
    parser.add_argument("--timeout", type=int, default=120)
    args = parser.parse_args()
    try:
        report = verify(args)
    except (OSError, RuntimeError, subprocess.SubprocessError) as error:
        parser.exit(1, f"scalar compiler verification failed: {error}\n")
    summary = {"status": report["status"], "cases": len(report["cases"]), "self_hosting": False}
    if args.verify_rebuild:
        summary["native_compiler_rebuild"] = report["native_compiler_rebuild"]["status"]
    print(json.dumps(summary))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
