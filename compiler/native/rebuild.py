#!/usr/bin/env python3
"""Rebuild and test the scalar compiler in an unpacked Oxid compiler kit."""
from __future__ import annotations

import argparse
import hashlib
import importlib.util
import json
import os
from pathlib import Path, PurePosixPath
import tempfile


PROJECT = Path("compiler/native")
SEED = PROJECT / "bin/oxid-scalar-compiler"
ROOT = Path(__file__).resolve().parents[2]


def require(condition: bool, message: str) -> None:
    if not condition:
        raise ValueError(message)


def unique_fields(items):
    result = {}
    for key, value in items:
        require(key not in result, f"duplicate manifest field: {key}")
        result[key] = value
    return result


def stage_kit(root: Path, work: Path) -> str:
    """Use only manifest-listed inputs. Obtain the kit from a trusted source."""
    path = root / PROJECT / "manifest.json"
    require(path.is_file() and not path.is_symlink(), "missing compiler kit manifest")
    manifest = json.loads(path.read_bytes(), object_pairs_hook=unique_fields)
    require(isinstance(manifest, dict) and set(manifest) == {"target", "compiler", "files"}
            and manifest["compiler"] == SEED.as_posix() and isinstance(manifest["target"], str),
            "invalid compiler kit manifest")
    files = manifest["files"]
    required = {SEED.as_posix(), "compiler/native/build.py", "compiler/native/rebuild.py",
                "compiler/native/runtime.c", "compiler/native/src/main.ox"}
    require(isinstance(files, dict) and required <= files.keys(), "missing compiler kit inputs")
    for name, expected in files.items():
        relative = PurePosixPath(name)
        require(bool(relative.parts) and not relative.is_absolute() and ".." not in relative.parts
                and relative.as_posix() == name and "\\" not in name, "invalid compiler kit path")
        source = root
        for component in relative.parts:
            source /= component
            require(not source.is_symlink(), f"unexpected symbolic link: {name}")
        require(source.is_file(), f"missing compiler kit input: {name}")
        data = source.read_bytes()
        require(hashlib.sha256(data).hexdigest() == expected, f"checksum mismatch: {name}")
        target = work / relative
        target.parent.mkdir(parents=True, exist_ok=True)
        with target.open("xb") as stream:
            stream.write(data)
    (work / SEED).chmod(0o755)
    return manifest["target"]


def rebuild(root: Path, clang: Path, output: Path) -> dict:
    output = output.absolute()
    require(not os.path.lexists(output), "output already exists")
    with tempfile.TemporaryDirectory(prefix=".oxid-rebuild-", dir=output.parent) as directory:
        work = Path(directory)
        kit = work / "kit"
        target = stage_kit(root, kit)
        project = kit / PROJECT
        spec = importlib.util.spec_from_file_location("kit_build", project / "build.py")
        driver = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(driver)
        try:
            require(target == driver.host_target(), "compiler kit does not match this host")
            tools = work / "tools"
            tools.mkdir()
            name = driver.linker_name(target)
            linker = (Path(os.environ.get("OXID_LLVM_BIN", clang.parent)) / name).resolve(strict=True)
            require(linker.is_file() and os.access(linker, os.X_OK), f"missing executable {name}")
            (tools / name).symlink_to(linker)
            environment = {"PATH": str(tools)}
            if "LD_LIBRARY_PATH" in os.environ:
                environment["LD_LIBRARY_PATH"] = os.environ["LD_LIBRARY_PATH"]
            compiler = kit / SEED
            generations = []
            for number in range(1, 4):
                destination = work / f"compiler-{number}"
                build = driver.build(compiler, project / "src/main.ox", clang, driver.DEFAULT_RUNTIME,
                                     destination, "release", entry_mode="process",
                                     linker_environment=environment)
                generations.append({key: build[key] for key in ("compiler_sha256", "module_sha256", "sha256")})
                compiler = destination
            for field in ("sha256", "module_sha256"):
                require(generations[1][field] == generations[2][field],
                        f"compiler generations 2 and 3 differ in {field}")
            probe, executable = work / "check.ox", work / "check"
            probe.write_text("fn main() -> i32 { return 6 * 7; }\n", encoding="ascii")
            driver.build(compiler, probe, clang, driver.DEFAULT_RUNTIME, executable, "release",
                         linker_environment=environment)
            result = driver.invoke([str(executable)], 30, work, environment={})
            require((result.returncode, result.stdout, result.stderr) == (0, b"42\n", b""),
                    "rebuilt compiler produced an incorrect program")
        except driver.BuildError as error:
            raise ValueError(str(error)) from error
        os.link(compiler, output, follow_symlinks=False)
    return {"compiler": "oxid-scalar-compiler", "target": target, "output": str(output),
            "generations": generations, "program_result": 42}


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("output", type=Path, help="new compiler executable")
    parser.add_argument("--clang", required=True, type=Path)
    args = parser.parse_args()
    try:
        receipt = rebuild(ROOT, args.clang.absolute(), args.output)
    except (ValueError, OSError) as error:
        parser.exit(1, f"rebuild failed: {error}\n")
    print(json.dumps(receipt, sort_keys=True))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
