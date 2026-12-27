#!/usr/bin/env python3
"""Build, edit and debug a complete multi-module price calculator on Linux."""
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
import threading
import time

ZONES = 88
ROUTES = 10
WEIGHTS = 38
MODULE = "zone_87.ox"
RESULT = 956_381_360


def require(value, message):
    if not value:
        raise ValueError(message)


def sha256(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def generate(root):
    """Every route has a disjoint table. Main exercises every return path."""
    (root / "oxid.toml").write_text(
        '[project]\nname = "tariff"\nedition = "typed-preview"\n'
        'version = "0.1.0"\nentry = "main.ox"\n'
        '[build]\nentry-mode = "result"\nreproducible = true\n'
        '[execution]\npolicy = "hosted"\n', encoding="utf-8")
    main = []
    for zone in range(ZONES):
        main.append(f"mod zone_{zone};")
        lines = ["struct Parcel { weight: i32 }"]
        for route in range(ROUTES):
            lines += [f"fn route_{route}(parcel: &Parcel) -> i32 {{",
                      "    let weight = parcel.weight;"]
            base = 65 * (zone * ROUTES + route) + 7
            for weight in range(WEIGHTS):
                cost = base + weight + weight * weight // 64
                lines += [f"    if weight <= {weight} {{", f"        return {cost};", "    }"]
            lines += ["    return 0;", "}"]
        lines += ["pub fn total(weight: i32) -> i32 {",
                  "    let parcel = Parcel { weight: weight };", "    let mut cost = 0;"]
        lines += [f"    cost = cost + route_{route}(&parcel);" for route in range(ROUTES)]
        lines += ["    return cost;", "}"]
        (root / f"zone_{zone}.ox").write_text("\n".join(lines) + "\n", encoding="utf-8")
    main += ["fn main() -> i32 {", "    let mut sum = 0;", "    let mut weight = 0;",
             f"    while weight <= {WEIGHTS} {{"]
    main += [f"        sum = sum + crate::zone_{z}::total(weight);" for z in range(ZONES)]
    main += ["        weight = weight + 1;", "    }", "    return sum;", "}"]
    (root / "main.ox").write_text("\n".join(main) + "\n", encoding="utf-8")


def inventory(root):
    files = sorted(root.glob("*.ox"))
    lines = functions = 0
    hashes = {"oxid.toml": sha256(root / "oxid.toml")}
    for path in files:
        hashes[path.name] = sha256(path)
        source = path.read_text(encoding="utf-8")
        lines += len(source.splitlines())
        functions += source.count("fn ")
    return dict(modules=len(files), lines=lines, functions=functions, inputs=hashes)


def revise(original):
    # The old price occurs exactly once among the 33,440 entries.
    require(original.count("return 56959;") == 1, "missing unique price")
    return original.replace("return 56959;", "let price = 56959;\n        return price + 1;")


def check_debug(text, line, edited):
    require(re.search(rf"Breakpoint 1, route_6 .*zone_87\.ox:{line}\b", text),
            "debugger did not stop on the requested line")
    require(re.search(r"#1\b.*\btotal\b.*zone_87\.ox:", text)
            and re.search(r"#2\b.*\bmain\b.*main\.ox:", text), "wrong stack")
    require(re.search(r"(?m)^weight = 11$", text), "wrong local weight")
    if edited:
        require(re.search(r"(?m)^price = 56959$", text), "wrong local price")
    require("exited normally" in text, "debugged program failed")


def debug(root, exe, env, gdb, dwarfdump, edited, output):
    lines = (root / MODULE).read_text(encoding="utf-8").splitlines()
    statement = "        return price + 1;" if edited else "        return 56959;"
    line = lines.index(statement) + 1
    verified = subprocess.run([dwarfdump, "--verify", exe], env=env, cwd=root,
                              text=True, stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
                              timeout=180, check=True)
    require("No errors." in verified.stdout, "DWARF verification failed")
    commands = ["set auto-load off", "set debuginfod enabled off", "set disable-randomization off",
                f"break {MODULE}:{line}", "run", "backtrace 6", "info locals", "continue"]
    args = [gdb, "-nx", "--batch"]
    for command in commands:
        args.extend(["-ex", command])
    result = subprocess.run([*args, exe], env=env, cwd=root, text=True, timeout=180,
                            stdout=subprocess.PIPE, stderr=subprocess.STDOUT)
    output.write_text(result.stdout, encoding="utf-8")
    result.check_returncode()
    check_debug(result.stdout, line, edited)
    return dict(source=MODULE, line=line, log=output.name, sha256=sha256(output))


def run_binary(root, exe, expected):
    result = subprocess.run([exe], cwd=root, env={}, input=b"", capture_output=True,
                            timeout=60, check=True)
    require(result.stdout == f"{expected}\n".encode() and not result.stderr,
            f"incorrect result {result!r}")
    return dict(result=expected, bytes=exe.stat().st_size, sha256=sha256(exe))


def read_session(stream, action):
    for raw in stream:
        row = json.loads(raw)
        require(row.get("kind") != "diagnostic", f"{action} failed {row}")
        if row.get("kind") != "build-session":
            continue
        require(row.get("success") is True, f"{action} failed {row}")
        fields = ("parsed_modules", "reused_modules", "reused_graphs", "reused_functions")
        expected = {"initial": (89, 0, 0, 0), "unchanged": (0, 89, 1, 0),
                    "edit": (1, 88, 0, 968), "restore": (1, 88, 0, 968)}
        require(all(type(row.get(k)) is int for k in fields)
                and tuple(row[k] for k in fields) == expected[action],
                f"unexpected reuse on {action} {row}")
        return row
    raise ValueError(f"session ended during {action}")


def verify(compiler, llvm, gdb, output):
    require(platform.system() == "Linux", "this check uses Linux GDB")
    output.mkdir(parents=True, exist_ok=False)
    with tempfile.TemporaryDirectory(prefix="oxid-tariff-") as wd:
        root = Path(wd)
        env = dict(os.environ, OXID_LLVM_BIN=str(llvm), DEBUGINFOD_URLS="", LC_ALL="C",
                   OXID_CACHE_DIR=str(root / "cache"))
        env.pop("OXID_PATH", None)
        generate(root)
        details = inventory(root)
        require((details["modules"], details["lines"], details["functions"]) == (89, 105432, 969),
                "unexpected workload size")
        report = dict(compiler_sha256=sha256(compiler), platform=platform.platform(),
                      project=details, prices=ZONES * ROUTES * WEIGHTS, builds=[])
        for tool in (gdb, llvm / "llvm-dwarfdump"):
            report[tool.name] = subprocess.check_output([tool, "--version"], env=env, text=True,
                                                       timeout=20).splitlines()[0]
        exe = root / ".oxid/bin/tariff"
        source = root / MODULE
        original = source.read_text(encoding="utf-8")
        revised = revise(original)
        command = [compiler, "build", "--profile=dev", "--debug-info", "--incremental",
                   "--session", "--message-format=json"]
        with (output / "compiler.log").open("wb") as log:
            start = time.monotonic()
            with subprocess.Popen(command, cwd=root, env=env, text=True, stdin=subprocess.PIPE,
                                  stdout=subprocess.PIPE, stderr=log) as child:
                # Bound the entire interaction even if a session stops responding.
                timer = threading.Timer(1800, child.kill)
                timer.start()
                try:
                    for action in ("initial", "unchanged", "edit", "restore"):
                        if action != "initial":
                            if action != "unchanged":
                                source.write_text(revised if action == "edit" else original,
                                                  encoding="utf-8")
                            start = time.monotonic()
                            child.stdin.write("\n")
                            child.stdin.flush()
                        row = read_session(child.stdout, action)
                        row.update(action=action, elapsed_seconds=time.monotonic() - start,
                                   input_sha256=sha256(source))
                        status = Path(f"/proc/{child.pid}/status").read_text()
                        row["compiler_peak_kib"] = int(re.search(r"VmHWM:\s+(\d+)", status)[1])
                        edited = action == "edit"
                        row.update(run_binary(root, exe, RESULT + int(edited)))
                        if action in ("initial", "edit"):
                            row["breakpoint"] = debug(root, exe, env, gdb, llvm / "llvm-dwarfdump",
                                                      edited, output / f"{action}.txt")
                        report["builds"].append(row)
                        print(json.dumps(row, sort_keys=True), flush=True)
                    child.stdin.close()
                    require(child.wait(timeout=30) == 0, "session failed on close")
                finally:
                    timer.cancel()
                    if child.poll() is None:
                        child.kill()
            require(inventory(root) == details, "inputs were not restored")
            require(len({row["sha256"] for row in report["builds"] if row["action"] != "edit"}) == 1,
                    "unchanged or restored executable differed")
            start = time.monotonic()
            subprocess.run([compiler, "build", "--profile=release"], cwd=root, env=env,
                           stdout=log, stderr=log, check=True, timeout=900)
            report["release"] = dict(elapsed_seconds=time.monotonic() - start,
                                     **run_binary(root, exe, RESULT))
        require(report["compiler_sha256"] == sha256(compiler), "compiler changed during run")
        report["status"] = "passed"
        (output / "result.json").write_text(json.dumps(report, indent=2) + "\n", encoding="utf-8")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("compiler", type=Path)
    parser.add_argument("--llvm-bin", required=True, type=Path)
    parser.add_argument("--gdb", default="gdb")
    parser.add_argument("--output", type=Path, required=True)
    options = parser.parse_args()
    gdb = shutil.which(options.gdb)
    require(gdb, "GDB is required")
    verify(options.compiler.resolve(strict=True), options.llvm_bin.resolve(strict=True),
           Path(gdb).resolve(), options.output.resolve())


if __name__ == "__main__":
    main()
