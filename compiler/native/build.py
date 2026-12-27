#!/usr/bin/env python3
"""Link LLVM emitted by the standalone Oxid scalar compiler.

This driver does not parse, typecheck, lower or emit Oxid. It accepts a complete
success stream from an explicitly supplied native compiler and invokes Clang
with the repository's scalar I/O adapter. An existing output is never replaced.
"""
from __future__ import annotations

import argparse
from contextlib import contextmanager
import hashlib
import json
import os
from pathlib import Path
import platform
import re
import shutil
import stat
import subprocess
import tempfile
import tomllib

DEFAULT_TARGET = "x86_64-unknown-linux-gnu"
ARM64_TARGET = "aarch64-unknown-linux-gnu"
MACOS_X64_TARGET = "x86_64-apple-macosx11.0.0"
MACOS_ARM64_TARGET = "arm64-apple-macosx11.0.0"
TARGETS = {
    ("Linux", "x86_64"): DEFAULT_TARGET, ("Linux", "arm64"): ARM64_TARGET,
    ("Darwin", "x86_64"): MACOS_X64_TARGET, ("Darwin", "arm64"): MACOS_ARM64_TARGET,
}
MACOS_TARGETS = (MACOS_X64_TARGET, MACOS_ARM64_TARGET)
SUFFIX = b'; Oxid scalar compiler end\n'
MAX_MODULE_BYTES = 16 * 1024 * 1024
DEFAULT_RUNTIME = Path(__file__).resolve().with_name("runtime.c")


class BuildError(RuntimeError):
    pass


def require(condition: bool, message: str) -> None:
    if not condition:
        raise BuildError(message)


def host_target() -> str:
    machine = platform.machine().lower()
    arch = {"amd64": "x86_64", "aarch64": "arm64"}.get(machine, machine)
    target = TARGETS.get((platform.system(), arch))
    if target is None:
        raise BuildError("this compiler requires Linux or macOS on x86-64 or ARM64")
    return target


def linker_name(target: str) -> str:
    return "ld64.lld" if target in MACOS_TARGETS else "ld.lld"


def macos_link_flags(clang: Path, cwd: Path, timeout: int,
                     environment: dict[str, str] | None) -> list[str]:
    sdk_setting = (environment or {}).get("SDKROOT") or os.environ.get("SDKROOT")
    if sdk_setting:
        sdk = Path(sdk_setting)
    else:
        selected = invoke(["/usr/bin/xcrun", "--sdk", "macosx", "--show-sdk-path"], timeout, cwd)
        require(selected.returncode == 0 and not selected.stderr, "xcrun could not select the macOS SDK")
        sdk = Path(os.fsdecode(selected.stdout.rstrip(b"\r\n")))
    require(sdk.is_absolute() and (sdk / "usr/lib/libSystem.tbd").is_file(),
            "set SDKROOT to a macOS SDK containing usr/lib/libSystem.tbd")
    linker = None
    if environment is not None and "PATH" in environment:
        linker = shutil.which("ld64.lld", path=environment["PATH"])
    if linker is None:
        linker = Path(os.environ.get("OXID_LLVM_BIN", clang.parent)) / "ld64.lld"
    linker = Path(linker)
    require(linker.is_absolute() and linker.is_file() and os.access(linker, os.X_OK),
            "LLVM ld64.lld is required alongside Clang or in OXID_LLVM_BIN")
    return ["-isysroot", str(sdk), f"--ld-path={linker}", "-Wl,-pie", "-Wl,-oso_prefix,."]


def module_prefix(target: str, entry_mode: str = "result") -> bytes:
    prefix = f'; Oxid scalar compiler 1\ntarget triple = "{target}"\n'.encode("ascii")
    if entry_mode == "process":
        return prefix + b"; entry mode = process\n"
    return prefix


PREFIX = module_prefix(DEFAULT_TARGET)


def compiler_command(compiler: Path, source: Path, target: str, entry_mode: str = "result") -> list[str]:
    command = [str(compiler), str(source)]
    if entry_mode == "process" or target != DEFAULT_TARGET:
        command.append(f"--target={target}")
    if entry_mode == "process":
        command.append("--entry-mode=process")
    return command


def module_from_result(result: subprocess.CompletedProcess[bytes], target: str = DEFAULT_TARGET,
                       entry_mode: str = "result") -> bytes:
    if result.returncode != 0:
        raw_detail = result.stderr[:8192].decode("utf-8", errors="replace")
        detail = "".join(character if character.isprintable() else " " for character in raw_detail).strip()
        suffix = f"\n{detail}" if detail else ""
        raise BuildError(f"compiler failed with status {result.returncode}{suffix}")
    require(not result.stderr, "compiler emitted diagnostics on its success path")
    data = result.stdout
    require(0 < len(data) <= MAX_MODULE_BYTES, "compiler output size is invalid")
    require(entry_mode in ("result", "process"), "unknown entry mode")
    require(data.startswith(module_prefix(target)) and data.endswith(SUFFIX),
            "incomplete compiler output or target mismatch")
    require(data.startswith(module_prefix(target, "process")) == (entry_mode == "process"),
            "compiler output entry mode mismatch")
    require(data.count(b"; Oxid scalar compiler 1\n") == 1 and data.count(SUFFIX) == 1,
            "ambiguous compiler output framing")
    require(all(byte in (9, 10, 13) or 32 <= byte < 127 for byte in data), "non-ASCII compiler output")
    # Never remove a trailing main result, diagnostic line, banner or prefix.
    # LLVM's verifier/Clang must independently accept the exact retained bytes.
    return data


def invoke(command: list[str], timeout: int, cwd: Path,
           environment: dict[str, str] | None = None) -> subprocess.CompletedProcess[bytes]:
    try:
        return subprocess.run(command, cwd=cwd, stdin=subprocess.DEVNULL,
                              stdout=subprocess.PIPE, stderr=subprocess.PIPE,
                              timeout=timeout, check=False, env=environment)
    except (OSError, subprocess.TimeoutExpired) as error:
        raise BuildError(f"cannot complete {Path(command[0]).name}: {error}") from error


def build(compiler: Path, source: Path, clang: Path, runtime: Path,
          destination: Path, profile: str, timeout: int = 120, evidence: Path | None = None,
          entry_mode: str = "result", linker_environment: dict[str, str] | None = None,
          *, package_graph: str | None = None, heap_limit: int | None = None) -> dict:
    target = host_target()
    compiler = compiler.resolve(strict=True)
    source = source.resolve(strict=True)
    clang = clang.resolve(strict=True)
    runtime = runtime.resolve(strict=True)
    if heap_limit is not None:
        require(runtime == DEFAULT_RUNTIME and type(heap_limit) is int and 0 <= heap_limit < 2**64,
                "heap-limit requires an unsigned byte count and the bundled runtime")
    destination = destination.absolute()
    require(profile in ("dev", "release"), "unknown build profile")
    require(entry_mode in ("result", "process"), "unknown entry mode")
    require(source.is_file() and runtime.is_file(), "source and runtime must be regular files")
    require(compiler.is_file() and os.access(compiler, os.X_OK), "compiler is not executable")
    require(clang.is_file() and os.access(clang, os.X_OK), "Clang is not executable")
    require(destination.parent.is_dir(), "output parent does not exist")
    require(not os.path.lexists(destination), "output already exists")
    if evidence is not None:
        evidence.mkdir(parents=True, exist_ok=False)
    command = compiler_command(compiler, source, target, entry_mode)
    if package_graph is not None:
        require(entry_mode == "process", "package builds require process mode")
        command.append("--packages=" + package_graph)
    result = invoke(command, timeout, source.parent, environment={})
    if evidence is not None:
        (evidence / "compiler.stdout").write_bytes(result.stdout)
        (evidence / "compiler.stderr").write_bytes(result.stderr)
        (evidence / "compiler.json").write_text(json.dumps({
            "command": result.args, "status": result.returncode,
            "source_sha256": hashlib.sha256(source.read_bytes()).hexdigest(),
        }, indent=2) + "\n")
    module = module_from_result(result, target, entry_mode)
    with tempfile.TemporaryDirectory(prefix=".oxid-scalar-build-", dir=destination.parent) as directory:
        staging = Path(directory)
        module_path = staging / "program.ll"
        binary = staging / "program"
        module_path.write_bytes(module)
        command = [str(clang), "--no-default-config", f"--target={target}",
                   "-O0" if profile == "dev" else "-O2", "-Werror"]
        if target in MACOS_TARGETS:
            command.extend(macos_link_flags(clang, staging, timeout, linker_environment))
        else:
            command.append("-fuse-ld=lld")
        if runtime == DEFAULT_RUNTIME and b"call i32 @__oxid_scalar_print_float(" in module:
            command.append("-DOXID_SCALAR_FLOAT_OUTPUT")
        if runtime == DEFAULT_RUNTIME and b"\ndeclare i64 @__oxid_monotonic_millis()\n" in module:
            command.append("-DOXID_SCALAR_TIME")
        if runtime == DEFAULT_RUNTIME and b"\ndeclare i64 @__oxid_random_u32()\n" in module:
            command.append("-DOXID_RANDOM_U32")
        if runtime == DEFAULT_RUNTIME and b"\ndeclare i32 @__oxid_termination_scope_start()\n" in module:
            command.append("-DOXID_SCALAR_TERMINATION")
        if runtime == DEFAULT_RUNTIME and b"\ndeclare void @__oxid_bytebuf_start()\n" in module:
            command.append("-DOXID_SCALAR_HEAP")
            if heap_limit is not None:
                command.append(f"-DOXID_BYTEBUF_LIMIT={heap_limit}ULL")
            if (b"call i32 @__oxid_scalar_file_open(i32 23," in module
                    or b"call i64 @__oxid_scalar_file_io(i32 24," in module
                    or b"call i64 @__oxid_scalar_file_io(i32 25," in module):
                command.append("-DOXID_CHILD_RUNTIME")
            if b"\n@__oxid_record_vector_schemas = " in module:
                command.append("-DOXID_RECORD_VECTOR_SCHEMAS")
            if b"\ndeclare i64 @__oxid_scalar_environment_bytes(ptr, i32, ptr, i32)\n" in module:
                command.append("-DOXID_SCALAR_ENVIRONMENT")
        command.extend([str(module_path), str(runtime)])
        if b" = frem " in module or b" = call float @llvm.sqrt." in module or b" = call double @llvm.sqrt." in module:
            command.append("-lm")
        command.extend(["-o", str(binary)])
        linked = invoke(command, timeout, staging, environment=linker_environment)
        if evidence is not None:
            (evidence / "program.ll").write_bytes(module)
            (evidence / "clang.stdout").write_bytes(linked.stdout)
            (evidence / "clang.stderr").write_bytes(linked.stderr)
            (evidence / "clang.json").write_text(json.dumps({
                "command": command, "status": linked.returncode,
            }, indent=2) + "\n")
        require(linked.returncode == 0, "Clang rejected the emitted module: "
                + linked.stderr.decode("utf-8", errors="replace")[-4096:])
        require(binary.is_file() and not binary.is_symlink(), "Clang did not produce a regular executable")
        mode = stat.S_IMODE(binary.stat().st_mode)
        require(bool(mode & 0o111), "Clang output is not executable")
        with binary.open("rb") as stream:
            os.fsync(stream.fileno())
            digest = hashlib.file_digest(stream, "sha256").hexdigest()
        # Same-filesystem hard-link publication is atomic and fails if any
        # process creates a file/symlink at destination during compilation.
        try:
            os.link(binary, destination, follow_symlinks=False)
        except FileExistsError as error:
            raise BuildError("output appeared during compilation; it was preserved") from error
        if target not in MACOS_TARGETS:
            directory_fd = os.open(destination.parent, os.O_RDONLY | os.O_DIRECTORY)
            try:
                os.fsync(directory_fd)
            finally:
                os.close(directory_fd)
    return {"output": str(destination), "sha256": digest, "profile": profile, "target": target,
            "entry_mode": entry_mode,
            "module_sha256": hashlib.sha256(module).hexdigest(),
            "compiler_sha256": hashlib.sha256(compiler.read_bytes()).hexdigest(),
            "runtime_sha256": hashlib.sha256(runtime.read_bytes()).hexdigest(),
            "self_hosting": False}


PROJECT_SOURCE_LIMIT = 2 * 1024 * 1024
RESERVED = frozenset("""
    crate std alloc self super bool i32 u8 fn struct mod use pub let mut return break continue if
    while else true false import macro macro_rules const for loop match async await move ref unsafe
    extern enum trait impl type null and or
""".split())


@contextmanager
def project_directory(root: Path, relative: Path):
    """Open each component under the supplied directory without following links."""
    flags = os.O_RDONLY | os.O_DIRECTORY | os.O_NOFOLLOW
    parent = os.open(root, flags)
    try:
        for part in relative.parts:
            child = os.open(part, flags, dir_fd=parent)
            os.close(parent)
            parent = child
        yield parent
    finally:
        os.close(parent)


def project_file(root: Path, relative: Path, limit: int) -> bytes:
    with project_directory(root, relative.parent) as parent:
        fd = os.open(relative.name, os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK, dir_fd=parent)
        with os.fdopen(fd, "rb") as stream:
            require(stat.S_ISREG(os.fstat(fd).st_mode), f"{relative} must be a regular file")
            data = stream.read(limit + 1)
            require(len(data) <= limit, f"project input too large: {relative}")
            return data


def module_files(root: Path, entry_file: Path):
    """Copy candidates without interpreting mod declarations. The compiler resolves them."""
    flags = os.O_RDONLY | os.O_DIRECTORY | os.O_NOFOLLOW
    visited = 0

    def walk(directory: int, path: Path, depth: int):
        nonlocal visited
        require(depth <= 32, "module directory nesting exceeds 32")
        entries = []
        with os.scandir(directory) as listing:
            for entry in listing:
                visited += 1
                require(visited <= 4096, f"too many entries under {entry_file.parent}")
                if re.fullmatch(r"[a-zA-Z_][a-zA-Z0-9_]*(?:\.ox)?", entry.name):
                    entries.append(entry.name)
        folded = set()
        for name in sorted(entries):
            relative = path / name
            info = os.stat(name, dir_fd=directory, follow_symlinks=False)
            require(not stat.S_ISLNK(info.st_mode), f"unexpected source link: {relative}")
            if name.endswith(".ox"):
                require(stat.S_ISREG(info.st_mode), f"expected a regular file: {relative}")
            elif not stat.S_ISDIR(info.st_mode):
                continue
            require(name.lower() not in folded, f"ambiguous module path: {relative}")
            folded.add(name.lower())
            if name.endswith(".ox"):
                if relative != entry_file:
                    yield relative
            else:
                child = os.open(name, flags, dir_fd=directory)
                try:
                    yield from walk(child, relative, depth + 1)
                finally:
                    os.close(child)

    with project_directory(root, entry_file.parent) as directory:
        yield from walk(directory, entry_file.parent, 0)


def framed(value: bytes) -> bytes:
    return len(value).to_bytes(8, "little") + value


def library_checksum(files: dict[str, bytes]) -> str:
    """Fingerprint the exact library sources staged for compilation."""
    digest = hashlib.sha256()
    digest.update(framed(b"oxid-typed-local-source-v1"))
    digest.update(framed(b"src/lib.ox"))
    digest.update(len(files).to_bytes(8, "little"))
    for name, data in sorted(files.items()):
        digest.update(b"F")
        digest.update(framed(name.encode("ascii")))
        digest.update(framed(data))
    return "sha256:" + digest.hexdigest()


def local_lock(packages: dict, edges: dict) -> bytes:
    """Canonical typed-local-v1 format written by oxid lock."""
    identifiers = {
        alias: hashlib.sha256(framed(b"oxid-typed-local-package-v1")
                              + framed(row["path"].encode("ascii"))).hexdigest()
        for alias, row in packages.items()
    }
    lines = ["version = 2", 'kind = "typed-local-v1"', f'root = "{identifiers[""]}"']
    for alias, identifier in sorted(identifiers.items(), key=lambda item: item[1]):
        lines.extend(("", "[[package]]", f'id = "{identifier}"'))
        row = packages[alias]
        for field in ("path", "name", "version", "edition", "entry", "manifest", "sources"):
            lines.append(f"{field} = {json.dumps(row[field])}")
    dependencies = [(identifiers[owner], alias, identifiers[alias])
                    for owner, children in edges.items() for alias in children]
    for owner, alias, target in sorted(dependencies):
        lines.extend(("", "[[dependency]]", f'owner = "{owner}"',
                      f'alias = "{alias}"', f'package = "{target}"'))
    return ("\n".join(lines) + "\n").encode("ascii")


def build_project(compiler: Path, root: Path, clang: Path, runtime: Path, destination: Path,
                  profile: str | None = None, timeout: int = 120, evidence: Path | None = None,
                  linker_environment: dict[str, str] | None = None, *, test_name: str | None = None,
                  locked: bool = False) -> dict:
    """Stage a process application or one declared test with its local libraries."""
    inputs = {}
    sources = {}
    packages = {}
    names = set()
    remaining = PROJECT_SOURCE_LIMIT

    def read(relative: Path, maximum: int) -> bytes:
        raw = project_file(root, relative, maximum)
        inputs[relative.as_posix()] = hashlib.sha256(raw).hexdigest()
        return raw

    def package(location: Path, alias: str) -> dict:
        nonlocal remaining
        manifest = location / "oxid.toml"
        if alias:
            require(not os.path.lexists(root / location / "oxid.lock"),
                    f"{location}: nested lockfiles require the full Oxid toolchain")
        try:
            data = tomllib.loads(read(manifest, 65536).decode("utf-8"))
        except (ValueError, RecursionError) as error:
            raise BuildError(f"invalid manifest: {manifest}") from error
        supported = {"project", "dependencies"}
        if not alias:
            supported.update(("build", "tests", "execution"))
        require(data.keys() <= supported, f"unsupported settings in {manifest}")
        info = data.get("project")
        require(isinstance(info, dict) and info.keys() <= {"name", "version", "edition", "kind", "entry"},
                f"invalid project section in {manifest}")
        name = info.get("name")
        version = info.get("version")
        require(isinstance(name, str) and re.fullmatch(r"[a-zA-Z][a-zA-Z0-9_-]{0,63}", name)
                and name.lower() not in names, f"invalid or duplicate project name in {manifest}")
        names.add(name.lower())
        require(isinstance(version, str) and re.fullmatch(r"(?:0|[1-9][0-9]*)(?:\.(?:0|[1-9][0-9]*)){2}", version),
                f"unsupported project version in {manifest}")
        kind, entry = ("lib", "src/lib.ox") if alias else ("bin", "src/main.ox")
        require(info.get("edition") == "typed-preview" and info.get("kind", kind) == kind
                and info.get("entry", entry) == entry, f"expected a typed-preview {entry} in {manifest}")
        require(isinstance(data.get("dependencies", {}), dict), f"invalid dependencies in {manifest}")
        packages[alias] = {"path": location.as_posix(), "name": name, "version": version,
                           "edition": info["edition"], "entry": entry,
                           "manifest": inputs[manifest.as_posix()], "sources": "root"}
        if not alias and test_name is not None:
            tests = data.get("tests")
            require(isinstance(tests, dict) and test_name in tests and test_name
                    and len(test_name) <= 128 and test_name.isprintable(),
                    "expected a test name declared under [tests]")
            entry = tests[test_name]
            require(isinstance(entry, str) and re.fullmatch(r"tests/[A-Za-z0-9_-]{1,128}\.ox", entry),
                    "expected a test source under tests/ such as tests/smoke.ox")
        entry_file = location / entry
        source = read(entry_file, remaining)
        remaining -= len(source)
        sources[alias] = (entry_file, source)
        return data

    try:
        lock = read(Path("oxid.lock"), 2 * 1024 * 1024)
    except FileNotFoundError:
        require(not locked, "--locked requires oxid.lock")
        lock = None
    app = package(Path(), "")
    settings = app.get("build")
    require(isinstance(settings, dict) and settings.keys() <= {"entry-mode", "profile", "backend", "reproducible"}
            and settings.get("entry-mode") == "process" and settings.get("backend", "llvm") == "llvm"
            and isinstance(settings.get("reproducible", False), bool),
            "expected an LLVM process application")
    default_profile = settings.get("profile", "dev")
    require(default_profile in ("bounded", "dev", "release"), "unsupported application profile")
    if profile is None:
        profile = "dev" if default_profile == "bounded" else default_profile
    execution = app.get("execution", {})
    require(isinstance(execution, dict) and execution.keys() <= {"policy", "heap-limit"}
            and (not execution or execution.get("policy") == "hosted"),
            "unsupported execution settings")
    heap_limit = execution.get("heap-limit")
    deps = app.get("dependencies", {})
    require(len(deps) <= 32, "expected at most 32 direct local dependencies")
    aliases = sorted(deps)
    folded_aliases = {key.lower() for key in deps}
    require(len(folded_aliases) == len(deps), "dependency aliases must be distinct")
    folders = set()
    edges = {}
    for alias in aliases:
        require(re.fullmatch(r"[A-Za-z_][A-Za-z0-9_]{0,63}", alias) and alias not in RESERVED,
                "invalid dependency alias")
        folder = deps[alias]
        require(isinstance(folder, str) and re.fullmatch(r"packages/[A-Za-z0-9_-]{1,64}", folder)
                and folder.lower() not in folders, f"expected a distinct packages directory for {alias}")
        folders.add(folder.lower())
        sub = package(Path(folder), alias).get("dependencies", {})
        for other, relative in sub.items():
            require(other in deps and isinstance(deps[other], str) and relative == "../" + deps[other].split("/")[-1],
                    f"{alias}: library dependencies must use the same sibling path and alias as the application")
        edges[alias] = set(sub)
    pending = set(aliases)
    while pending:
        ready = {alias for alias in pending if not edges[alias].intersection(pending)}
        require(ready, "package dependency cycle")
        pending -= ready
    matrix = "".join("1" if other in edges[alias] else "0" for alias in aliases for other in aliases)
    graph = ",".join(aliases) + ":" + matrix
    require(len(graph) + len("--packages=") <= 4096, "package graph is too large")
    with tempfile.TemporaryDirectory(prefix="oxid-packages-") as directory:
        staged = Path(directory).resolve(strict=True)
        # An entry outside src/main.ox must not shadow a sibling main.ox.
        entry = staged / ("app-entry.ox" if aliases or test_name is not None else "main.ox")
        paths = {}
        for alias, (entry_file, source) in sources.items():
            path = staged / (alias + ".ox") if alias else entry
            require(len(paths) < 128, "expected at most 128 Oxid source files in the project")
            with path.open("xb") as output:
                output.write(source)
            paths[path] = entry_file
            files = {"src/lib.ox": source} if alias else {}
            for relative in module_files(root, entry_file):
                module = relative.relative_to(entry_file.parent)
                # The alias and its directory belong only to the library.
                require(alias or Path(module.parts[0]).stem.lower() not in folded_aliases,
                        f"module path conflicts with a dependency: {relative}")
                require(len(paths) < 128, "expected at most 128 Oxid source files in the project")
                data = read(relative, remaining)
                remaining -= len(data)
                path = staged / alias / module
                path.parent.mkdir(parents=True, exist_ok=True)
                with path.open("xb") as output:
                    output.write(data)
                paths[path] = relative
                if alias:
                    files[(Path("src") / module).as_posix()] = data
            if alias and lock is not None:
                packages[alias]["sources"] = library_checksum(files)
        if lock is not None:
            require(lock == local_lock(packages, {"": aliases, **edges}),
                    "oxid.lock does not match the local manifests, dependencies or library sources")
        try:
            result = build(compiler, entry, clang, runtime, destination, profile, timeout, evidence,
                           "process", linker_environment, package_graph=graph if aliases else None,
                           heap_limit=heap_limit)
        except BuildError as error:
            detail = str(error)
            for staged_path, path in paths.items():
                detail = detail.replace(str(staged_path), str(path))
            raise BuildError(detail) from error
    if test_name is not None:
        result["test"] = test_name
    result["inputs"] = inputs
    result["heap_limit"] = heap_limit
    result["dependencies"] = {alias: sorted(edges[alias]) for alias in aliases}
    return result


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("source", type=Path)
    parser.add_argument("output", type=Path)
    parser.add_argument("--compiler", type=Path, required=True,
                        help="native oxid-scalar-compiler built in process entry mode")
    parser.add_argument("--clang", type=Path, required=True)
    parser.add_argument("--runtime", type=Path, default=DEFAULT_RUNTIME)
    parser.add_argument("--project", action="store_true",
                        help="read a local process project from a directory containing oxid.toml")
    parser.add_argument("--locked", action="store_true",
                        help="with --project, require a matching local oxid.lock")
    parser.add_argument("--test", metavar="NAME",
                        help="with --project, build a named test executable instead of the application")
    parser.add_argument("--profile", choices=("dev", "release"))
    parser.add_argument("--entry-mode", choices=("result", "process"))
    parser.add_argument("--evidence", type=Path)
    args = parser.parse_args()
    try:
        if args.project:
            require(args.entry_mode in (None, "process"), "project entry mode must match the manifest")
            receipt = build_project(args.compiler, args.source, args.clang, args.runtime, args.output,
                                    args.profile, evidence=args.evidence, test_name=args.test, locked=args.locked)
        else:
            require(not args.locked, "--locked requires --project")
            require(args.test is None, "--test requires --project")
            receipt = build(args.compiler, args.source, args.clang, args.runtime, args.output,
                            args.profile or "dev", evidence=args.evidence, entry_mode=args.entry_mode or "result")
    except (BuildError, OSError) as error:
        parser.exit(1, f"build failed: {error}\n")
    print(json.dumps(receipt, sort_keys=True))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
