#!/usr/bin/env python3
"""Verify an offline installation and optionally upgrade and roll back."""
from __future__ import annotations

import argparse
import hashlib
import json
import os
from pathlib import Path
import platform
import shutil
import stat
import subprocess
import sys
import tarfile
import tempfile
import zipfile

from check_release_gates import TAG_PATTERN, load_package_version
from package_release import GUIDES, OFFLINE_FILES, PACKAGE_FILES, guide_bytes
from release_runtime import TARGETS, runtime_manifest


ROOT = Path(__file__).resolve().parents[1]
PUBLISHED_ARCHIVES = {
    "0.8.0": {
        "oxid-linux-x86_64.tar.gz": "ed7b85d9a924e59cc20eddd6e6f1bd3021eeae8bd2a41db2042ede60da906773",
        "oxid-macos-aarch64.tar.gz": "0072aa3c941da266371d51fd633165166378bb6ec50b34b8b0842ffa91a1c881",
        "oxid-macos-x86_64.tar.gz": "9da4e0c07bedc485149ab9a5643562ce57ebe9760e14f40e51ee39ef5d5bfdb3",
        "oxid-windows-x86_64.zip": "4772e3524d10ffeec62df841074149b3b844ae60c410204e5cfabf0ce88e2cf9",
    },
    "0.9.0": {
        "oxid-linux-x86_64.tar.gz": "73359497b72e367353ad80a913880c582701c88a18e4a52fd188427f7c940aed",
        "oxid-macos-aarch64.tar.gz": "3cdc70ee46d458e8a4691277e4edfdd2bec34c3b0e56a4b87bf93173b69b3097",
        "oxid-macos-x86_64.tar.gz": "3708d3931903aadc97590cde4fa2ceaf0323440bffaacef957a7e16d35c1839a",
        "oxid-windows-x86_64.zip": "86d1354c02e79f56dcf8eb03ad2123789472098483fb6da46cbf96fd35bbb1ed",
    },
}


def run(args: list[str], cwd: Path, env: dict[str, str]) -> subprocess.CompletedProcess[bytes]:
    result = subprocess.run(args, cwd=cwd, env=env, capture_output=True, timeout=90)
    if result.returncode != 0:
        output = (result.stdout + result.stderr).decode("utf-8", errors="replace")
        raise ValueError(f"{Path(args[0]).name} {args[1]} exited with status {result.returncode}\n{output}")
    return result


def clean_environment() -> dict[str, str]:
    return {name: value for name, value in os.environ.items() if not name.upper().startswith("OXID_")}


def digest(path: Path) -> str:
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def archived_executable_digest(archive: Path) -> str:
    """Identify the single compiler at the archive root without extracting it."""
    if archive.suffix == ".zip":
        with zipfile.ZipFile(archive) as package:
            matches = [item for item in package.infolist() if item.filename == "oxid.exe"]
            if len(matches) != 1 or stat.S_IFMT(matches[0].external_attr >> 16) not in (0, stat.S_IFREG):
                raise ValueError("expected one root oxid.exe in the Windows archive")
            with package.open(matches[0]) as stream:
                return hashlib.file_digest(stream, "sha256").hexdigest()
    with tarfile.open(archive, "r:gz") as package:
        matches = [item for item in package if item.name == "oxid"]
        if len(matches) != 1 or not matches[0].isfile():
            raise ValueError("expected one regular root oxid in the Unix archive")
        with package.extractfile(matches[0]) as stream:
            return hashlib.file_digest(stream, "sha256").hexdigest()


def check_offline_files(archive: Path, version: str) -> bytes:
    """Check only the candidate. Published rollback archives predate the offline kit."""
    expected = {path.as_posix(): (guide_bytes(ROOT / path, version) if path in GUIDES
                                  else (ROOT / path).read_bytes()) for path in OFFLINE_FILES}
    expected["VERSION"] = (version + "\n").encode("ascii")

    required = {p.as_posix() for p in PACKAGE_FILES} | {"VERSION", "RUNTIME.json"}
    requirements = b""
    required.add("oxid.exe" if archive.suffix == ".zip" else "oxid")

    def check_member(name, regular, size, read):
        nonlocal requirements
        if name not in required or not regular:
            raise ValueError(f"unexpected or nonregular release file: {name}")
        required.remove(name)
        if name == "RUNTIME.json":
            if not 0 < size <= 65536:
                raise ValueError("invalid runtime manifest size")
            with read() as stream:
                requirements = stream.read(size + 1)
            if len(requirements) != size:
                raise ValueError("truncated runtime manifest")
            return
        if name not in expected:
            return
        body = expected[name]
        if size != len(body):
            raise ValueError(f"invalid offline release file: {name}")
        with read() as stream:
            if stream.read(size + 1) != body:
                raise ValueError(f"offline release file differs from source: {name}")
        del expected[name]

    if archive.suffix == ".zip":
        with zipfile.ZipFile(archive) as package:
            for item in package.infolist():
                check_member(item.filename, stat.S_ISREG(item.external_attr >> 16),
                             item.file_size, lambda: package.open(item))
    else:
        with tarfile.open(archive, "r:gz") as package:
            for item in package:
                check_member(item.name, item.isfile(), item.size, lambda: package.extractfile(item))
    if required:
        raise ValueError(f"missing offline release files: {sorted(required)}")
    return requirements


def check_runtime(executable: Path, asset: str, requirements: bytes) -> None:
    if asset not in TARGETS or asset != host_asset():
        raise ValueError("release asset does not match the installation host")
    if requirements != runtime_manifest(executable, asset):
        raise ValueError("RUNTIME.json differs from the installed binary")


def check_installed_binary(executable: Path, expected: str) -> None:
    if executable.is_symlink() or not executable.is_file() or digest(executable) != expected:
        raise ValueError("installed compiler differs from the release archive")


def check_version(oxid: str, version: str, work: Path, env: dict[str, str]) -> None:
    reported = run([oxid, "--version"], work, env)
    if reported.stdout.splitlines() != [f"Oxid {version}".encode()] or reported.stderr:
        raise ValueError(f"expected Oxid {version}, found {reported.stdout!r} {reported.stderr!r}")


def check_offline_example(oxid: str, work: Path, env: dict[str, str]) -> None:
    guide = (ROOT / "docs/OFFLINE.md").read_text(encoding="utf-8")
    _, opening, rest = guide.partition("```oxid\n")
    source, closing, _ = rest.partition("\n```")
    if not opening or not closing or not source:
        raise ValueError("missing runnable example in the offline guide")
    (work / "hello.ox").write_text(source + "\n", encoding="utf-8")
    result = run([oxid, "run", "hello.ox"], work, env)
    if result.stdout.splitlines() != [b"Hello, Oxid!"] or result.stderr:
        raise ValueError("unexpected output from the offline guide example")


def check_guides(oxid: str, work: Path, env: dict[str, str]) -> None:
    for guide in GUIDES:
        folder = work / guide.stem
        folder.mkdir()
        parts = (ROOT / guide).read_text(encoding="utf-8").split("```oxid\n")
        if len(parts) != 3 or any("\n```" not in part for part in parts[1:]):
            raise ValueError(f"expected a script and a typed example in {guide}")
        script, typed = (part.partition("\n```")[0] + "\n" for part in parts[1:])
        (folder / "order.ox").write_text(script, encoding="utf-8", newline="\n")
        script_result = run([oxid, "run", "order.ox"], folder, env)
        run([oxid, "new", "total", "--edition", "typed-preview"], folder, env)
        project = folder / "total"
        (project / "src/main.ox").write_text(typed, encoding="utf-8", newline="\n")
        for command in (["check"], ["fmt", "--check"], ["test"]):
            run([oxid, *command], project, env)
        typed_result = run([oxid, "run", "--entry-mode=result"], project, env)
        for result in (script_result, typed_result):
            if result.stdout.splitlines() != [b"42"] or result.stderr:
                raise ValueError(f"unexpected output from {guide}")


def prepare_typed_project(oxid: str, work: Path, env: dict[str, str]) -> tuple[Path, dict[Path, str]]:
    run([oxid, "new", "hello", "--edition=typed-preview"], work, env)
    project = work / "hello"
    manifest = project / "oxid.toml"
    with manifest.open("a", encoding="utf-8") as stream:
        stream.write('\n[dependencies]\nhelper = "helper"\n')
    entry = project / "src/main.ox"
    entry.write_text("use crate::helper::answer;\nfn main() -> i32 { return answer(); }\n",
                     encoding="utf-8")
    helper = project / "helper"
    (helper / "src").mkdir(parents=True)
    helper_manifest = helper / "oxid.toml"
    helper_manifest.write_text('[project]\nname = "helper"\nedition = "typed-preview"\n'
                               'kind = "lib"\nentry = "src/main.ox"\n', encoding="utf-8")
    helper_source = helper / "src/main.ox"
    helper_source.write_text("pub fn answer() -> i32 { return 6 * 7; }\n", encoding="utf-8")
    run([oxid, "lock", "--offline"], project, env)
    protected = [manifest, entry, project / "tests/smoke.ox",
                 helper_manifest, helper_source, project / "oxid.lock"]
    return project, {path: digest(path) for path in protected}


def check_files(expected: dict[Path, str]) -> None:
    for path, value in expected.items():
        if digest(path) != value:
            raise ValueError(f"existing file changed: {path}")


def check_typed_project(oxid: str, project: Path, expected: dict[Path, str],
                        env: dict[str, str]) -> None:
    run([oxid, "check", "--frozen"], project, env)
    tests = run([oxid, "test", "--frozen", "--message-format=json"], project, env)
    results = [json.loads(line) for line in tests.stdout.splitlines()]
    if not any(row.get("kind") == "test-result" and row.get("name") == "smoke"
               and row.get("success") is True for row in results) or tests.stderr:
        raise ValueError(f"unexpected test output {tests.stdout!r} {tests.stderr!r}")
    executed = run([oxid, "run", "--entry-mode=result", "--frozen"], project, env)
    if executed.stdout != b"42\n" or executed.stderr:
        raise ValueError(f"unexpected program output {executed.stdout!r} {executed.stderr!r}")
    check_files(expected)


def check_legacy_project(oxid: str, project: Path, artifact: Path,
                         expected: dict[Path, str], env: dict[str, str]) -> None:
    if project / "oxid.lock" in expected:
        run([oxid, "fetch", "--locked", "--offline"], project, env)
    run([oxid, "check", "src/main.ox"], project, env)
    execution = run([oxid, "run", "src/main.ox"], project, env)
    if execution.stdout != b"42\n" or execution.stderr:
        raise ValueError(f"existing project output changed: {execution.stdout!r} {execution.stderr!r}")

    retained = project.rename(project.with_name("existing-retained"))
    try:
        execution = run([oxid, "run", artifact.name], artifact.parent, env)
    finally:
        retained.rename(project)
    if execution.stdout != b"42\n" or execution.stderr:
        raise ValueError(f"compiled program output changed: {execution.stdout!r} {execution.stderr!r}")
    check_files(expected)


def verify(archive: Path, previous: tuple[Path, str] | None = None) -> None:
    version = load_package_version()
    if previous and previous[1] == version:
        raise ValueError("upgrade verification requires a previous release with a different version")
    env = clean_environment()
    windows = sys.platform == "win32"
    if windows:
        installer = ["pwsh", "-NoLogo", "-NoProfile", "-NonInteractive", "-File", str(ROOT / "install.ps1")]
    else:
        installer = ["sh", str(ROOT / "install.sh")]
    with tempfile.TemporaryDirectory(prefix="oxid-release-install-") as directory:
        work = Path(directory)
        install_dir = work / "installed"
        executable = install_dir / ("oxid.exe" if windows else "oxid")
        oxid = str(executable)

        def install_environment(source: Path) -> dict[str, str]:
            return dict(env, OXID_ARCHIVE=str(source), OXID_INSTALL_DIR=str(install_dir))

        def reject_damaged_archive(installed_digest: str) -> None:
            corrupt = work / "corrupt" / archive.name
            corrupt.parent.mkdir()
            shutil.copyfile(archive, corrupt)
            with corrupt.open("r+b") as stream:
                first = stream.read(1)
                if not first:
                    raise ValueError("cannot verify failure recovery with an empty archive")
                stream.seek(0)
                stream.write(bytes([first[0] ^ 1]))
            shutil.copyfile(Path(str(archive) + ".sha256"), Path(str(corrupt) + ".sha256"))
            refused = subprocess.run(installer, cwd=work, env=install_environment(corrupt),
                                     capture_output=True, timeout=90)
            if refused.returncode == 0 or b"Checksum verification failed." not in (
                refused.stdout + refused.stderr
            ):
                raise ValueError("installer did not reject the corrupted upgrade checksum")
            check_installed_binary(executable, installed_digest)

        requirements = check_offline_files(archive, version)
        candidate_digest = archived_executable_digest(archive)
        user_file = install_dir / "local-config.toml"
        user_config = b'profile = "personal"\n'
        user_digest = hashlib.sha256(user_config).hexdigest()
        if previous:
            previous_archive, previous_version = previous
            old_binary = archived_executable_digest(previous_archive)
            run(installer, work, install_environment(previous_archive))
            check_installed_binary(executable, old_binary)
            user_file.write_bytes(user_config)
            check_version(oxid, previous_version, work, env)

            run([oxid, "new", "existing"], work, env)
            project = work / "existing"
            entry = project / "src/main.ox"
            protected = [entry, project / "oxid.toml"]
            if version_core(previous_version) >= (0, 9, 0):
                dependency = project / "dep"
                source = dependency / "src/main.ox"
                source.parent.mkdir(parents=True)
                manifest = dependency / "oxid.toml"
                manifest.write_text('[project]\nname="fixture"\nversion="0.1.0"\n'
                                    'entry="src/main.ox"\n', encoding="utf-8")
                source.write_text("fn answer() { return 6 * 7; }\n", encoding="utf-8")
                entry.write_text('use "fixture";\nfn main() { print(answer()); }\n', encoding="utf-8")
                run([oxid, "add", "fixture", "./dep"], project, env)
                run([oxid, "lock", "--offline"], project, env)
                protected.extend([manifest, source, project / "oxid.lock"])
            else:
                entry.write_text("fn main() { print(6 * 7); }\n", encoding="utf-8")
            artifact = work / "standalone" / "existing.oxb"
            artifact.parent.mkdir()
            run([oxid, "compile", "src/main.ox", "-o", str(artifact)], project, env)
            data = project / "local-data.bin"
            data.write_bytes(b"saved data\x00\xff")
            protected.extend([artifact, data, user_file])
            expected = {path: digest(path) for path in protected}
            check_legacy_project(oxid, project, artifact, expected, env)

            reject_damaged_archive(old_binary)
            check_legacy_project(oxid, project, artifact, expected, env)

        run(installer, work, install_environment(archive))
        check_installed_binary(executable, candidate_digest)
        check_runtime(executable, archive.name, requirements)
        if not previous:
            user_file.write_bytes(user_config)
        check_files({user_file: user_digest})
        check_version(oxid, version, work, env)
        check_offline_example(oxid, work, env)
        check_guides(oxid, work, env)
        typed, typed_files = prepare_typed_project(oxid, work, env)
        typed_files[user_file] = user_digest
        check_typed_project(oxid, typed, typed_files, env)
        if previous:
            check_legacy_project(oxid, project, artifact, expected, env)
            run(installer, work, install_environment(previous_archive))
            check_installed_binary(executable, old_binary)
            check_version(oxid, previous_version, work, env)
            check_legacy_project(oxid, project, artifact, expected, env)
            check_files(typed_files)
        else:
            # A new platform has no prior binary, but must still preserve a
            # working installation and project after a failed replacement.
            reject_damaged_archive(candidate_digest)
            check_typed_project(oxid, typed, typed_files, env)

        run(installer, work, install_environment(archive))
        check_installed_binary(executable, candidate_digest)
        check_version(oxid, version, work, env)
        if previous:
            check_legacy_project(oxid, project, artifact, expected, env)
        check_typed_project(oxid, typed, typed_files, env)

    print(f"Installed and ran Oxid {version} from {archive.name}")
    if previous:
        print(f"Verified {previous[1]} to {version}, rejected a corrupted upgrade, rolled back "
              "and reinstalled with the projects, lockfiles, program and saved data intact.")
    else:
        print("Rejected a damaged replacement and reinstalled the same compiler with the "
              "project, lockfile and local configuration intact.")


def host_asset() -> str:
    system = {"linux": "linux", "darwin": "macos", "win32": "windows"}.get(sys.platform)
    machine = platform.machine().lower()
    arch = {"amd64": "x86_64", "arm64": "aarch64"}.get(machine, machine)
    if (system, arch) not in TARGETS.values():
        raise ValueError(f"no release archive for {sys.platform} {machine}")
    suffix = "zip" if system == "windows" else "tar.gz"
    return f"oxid-{system}-{arch}.{suffix}"


def fetch_previous(work: Path, asset: str, version: str, env: dict[str, str]) -> tuple[Path, str]:
    expected = PUBLISHED_ARCHIVES[version].get(asset)
    if expected is None:
        raise ValueError(f"Oxid {version} has no published archive for {asset}")
    folder = work / "previous"
    folder.mkdir()
    archive = folder / asset
    curl = "curl.exe" if sys.platform == "win32" else "curl"
    url = f"https://github.com/YanagiKH/Oxid/releases/download/v{version}/{asset}"
    run([curl, "--proto", "=https", "--proto-redir", "=https", "--tlsv1.2",
         "--fail", "--location", "--silent", "--show-error", "--retry", "2",
         "--retry-max-time", "50", "--connect-timeout", "15", "--max-time", "25",
         "--max-filesize", "1048576", "--output", str(archive), url], work, env)
    if archive.stat().st_size > 1048576 or digest(archive) != expected:
        raise ValueError(f"published archive checksum mismatch for {asset}")
    archive.with_name(asset + ".sha256").write_bytes(f"{expected}  {asset}\n".encode("ascii"))
    return archive, version


def version_core(version: str) -> tuple[int, int, int]:
    match = TAG_PATTERN.fullmatch(f"v{version}")
    if match is None:
        raise ValueError(f"invalid package version {version!r}")
    major, minor, patch = match.group(1, 2, 3)
    return int(major), int(minor), int(patch)


def newest_published_previous(candidate: str, asset: str) -> str | None:
    candidate_core = version_core(candidate)
    return max((version for version, archives in PUBLISHED_ARCHIVES.items()
                if asset in archives and version_core(version) < candidate_core),
               key=version_core, default=None)


def verify_archive(archive: Path, previous: tuple[Path, str] | None,
                   published_previous: str | None) -> None:
    if published_previous is None:
        verify(archive, previous)
        return
    asset = host_asset()
    if archive.name != asset:
        raise ValueError(f"expected the release archive for this host, {asset}")
    candidate = load_package_version()
    if published_previous == "auto":
        published_previous = newest_published_previous(candidate, asset)
        if published_previous is None:
            print(f"No earlier published archive for {asset}. Checking a fresh installation.")
            verify(archive)
            return
    if version_core(published_previous) >= version_core(candidate):
        raise ValueError("published upgrade baseline must be older than the candidate")
    with tempfile.TemporaryDirectory(prefix="oxid-published-archive-") as directory:
        baseline = fetch_previous(Path(directory), asset, published_previous, clean_environment())
        verify(archive, baseline)


def verify_binary(binary: Path, previous: tuple[Path, str] | None = None,
                  published_previous: str | None = None) -> None:
    asset = host_asset()
    env = clean_environment()
    with tempfile.TemporaryDirectory(prefix="oxid-candidate-archive-") as directory:
        work = Path(directory)
        for relative in (*PACKAGE_FILES, Path("Cargo.toml")):
            if relative.parts[0] != ".oxid":
                destination = work / relative
                destination.parent.mkdir(parents=True, exist_ok=True)
                shutil.copy2(ROOT / relative, destination)
        run([str(binary), "bootstrap"], work, env)
        run([sys.executable, "-B", str(ROOT / "scripts/package_release.py"), str(binary), asset], work, env)
        verify_archive(work / "dist" / asset, previous, published_previous)


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("archive", type=Path, nargs="?", help="local release archive with its .sha256 file")
    parser.add_argument("--binary", type=Path, help="build and install an archive from this compiler")
    parser.add_argument("--previous-archive", type=Path, help="older archive with its .sha256 file")
    parser.add_argument("--previous-version", help="version reported by the older compiler")
    parser.add_argument("--published-previous", choices=["auto", *sorted(PUBLISHED_ARCHIVES)],
                        help="use a pinned published baseline, or auto-select the newest older release for this host")
    args = parser.parse_args()
    if (args.archive is None) == (args.binary is None):
        parser.error("provide either an archive or --binary")
    if (args.previous_archive is None) != (args.previous_version is None):
        parser.error("provide both --previous-archive and --previous-version")
    if args.published_previous and args.previous_archive is not None:
        parser.error("choose either a local or a published previous archive")
    try:
        previous = ((args.previous_archive.resolve(strict=True), args.previous_version)
                    if args.previous_archive is not None else None)
        if args.binary is None:
            verify_archive(args.archive.resolve(strict=True), previous, args.published_previous)
        else:
            verify_binary(args.binary.resolve(strict=True), previous, args.published_previous)
    except (OSError, ValueError, KeyError, tarfile.TarError, zipfile.BadZipFile, EOFError, subprocess.TimeoutExpired) as error:
        print(f"Release installation failed: {error}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
