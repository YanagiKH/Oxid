#!/usr/bin/env python3
from __future__ import annotations

import gzip
import hashlib
import os
import shutil
import stat
import sys
import tarfile
import tempfile
import tomllib
import zipfile
from pathlib import Path

from release_runtime import TARGETS, runtime_manifest


GUIDES = (Path("docs/START.md"), Path("docs/START_ZH.md"), Path("docs/START_JP.md"))

OFFLINE_FILES = (
    *GUIDES,
    Path("LICENSE"),
    Path("LICENSE-APACHE"),
    Path("docs/OFFLINE.md"),
    Path("install.sh"),
    Path("install.ps1"),
)

PACKAGE_FILES = (
    *OFFLINE_FILES,
    Path(".oxid/bootstrap/compiler.oxb"),
    Path(".oxid/bootstrap/manifest.json"),
    Path("compiler/main.ox"),
    Path("compiler/providers.toml"),
    Path("stdlib/frontend/bytecode.ox"),
)


def required_package_files(root: Path) -> list[tuple[Path, str]]:
    files: list[tuple[Path, str]] = []
    for relative in PACKAGE_FILES:
        source = root / relative
        if source.is_symlink() or not source.is_file():
            raise SystemExit(f"required release file not found: {source}")
        files.append((source, relative.as_posix()))
    return files


def version_file(root: Path) -> bytes:
    try:
        with (root / "Cargo.toml").open("rb") as manifest:
            version = tomllib.load(manifest)["package"]["version"]
    except (KeyError, TypeError, ValueError, OSError) as error:
        raise SystemExit("cannot read package version from Cargo.toml") from error
    if not isinstance(version, str) or not version.isascii() or not version or any(
        char.isspace() or not char.isprintable() for char in version
    ):
        raise SystemExit("invalid package version in Cargo.toml")
    return (version + "\n").encode("ascii")


def guide_bytes(source: Path, version: str) -> bytes:
    """Keep the examples identical to the source and identify the packaged edition."""
    contents = source.read_bytes()
    if not contents.startswith(b"# Oxid "):
        raise ValueError(f"missing Oxid heading in {source.name}")
    return b"# Oxid " + version.encode("ascii") + contents[len(b"# Oxid"):]


def member_mode(name: str) -> int:
    return 0o755 if name in ("oxid", "oxid.exe") else 0o644


def write_zip(asset: Path, files: list[tuple[Path, str]]) -> None:
    with zipfile.ZipFile(asset, "w") as archive:
        for source, name in files:
            member = zipfile.ZipInfo(name)
            member.create_system = 3
            member.external_attr = (stat.S_IFREG | member_mode(name)) << 16
            member.compress_type = zipfile.ZIP_DEFLATED
            with source.open("rb") as stream:
                member.file_size = os.fstat(stream.fileno()).st_size
                with archive.open(member, "w") as output:
                    shutil.copyfileobj(stream, output)


def write_tar_gz(asset: Path, files: list[tuple[Path, str]]) -> None:
    with (
        asset.open("wb") as output,
        gzip.GzipFile(filename="", mode="wb", fileobj=output, mtime=0) as compressed,
        tarfile.open(fileobj=compressed, mode="w") as archive,
    ):
        for source, name in files:
            member = tarfile.TarInfo(name)
            member.mode = member_mode(name)
            with source.open("rb") as stream:
                member.size = os.fstat(stream.fileno()).st_size
                archive.addfile(member, stream)


def ensure_replaceable_output(path: Path) -> None:
    """Reject directories and any symlink without following links.

    Publish only replaces absent paths or non-symlink regular files. Existing
    directories or symlinks (including dangling ones) must stay untouched.
    """
    try:
        mode = path.lstat().st_mode
    except FileNotFoundError:
        return
    if not stat.S_ISREG(mode):
        raise SystemExit(
            f"refusing to overwrite non-regular-file output target: {path}"
        )


class PublishError(Exception):
    def __init__(self, message: str, keep: Path | None = None) -> None:
        super().__init__(message)
        self.keep = keep


def publish(prepared: list[tuple[Path, Path]], work_dir: Path) -> None:
    """Move prepared files to their final paths, attempting rollback on failure.

    Existing final files are first renamed into work_dir, then the new files are
    renamed into place, all within one directory tree on the same filesystem.
    This is a sequence of renames, not one atomic step: for a short time the
    final files may be missing, and a crash part way leaves the old files in
    work_dir.
    """
    undo: list[tuple[str, Path, Path]] = []
    try:
        for index, (_, final) in enumerate(prepared):
            if final.exists():
                backup = work_dir / f"previous-{index}-{final.name}"
                os.replace(final, backup)
                undo.append(("restore", backup, final))
        for new, final in prepared:
            os.replace(new, final)
            undo.append(("remove", new, final))
    except BaseException as error:
        # Attempt rollback after a publication exception. OSError failures
        # during rollback retain work_dir for recovery; repeated interruptions
        # and process crashes are outside this guarantee.
        problems = []
        for action, saved, final in reversed(undo):
            try:
                if action == "remove":
                    final.unlink()
                else:
                    os.replace(saved, final)
            except OSError as undo_error:
                problems.append(f"{final}: {undo_error}")
        if problems:
            raise PublishError(
                f"failed to publish release files: {error}; rollback failed for "
                + "; ".join(problems)
                + f"; previous files are kept in {work_dir}",
                keep=work_dir,
            ) from error
        if not isinstance(error, OSError):
            raise
        raise PublishError(
            f"failed to publish release files: {error}; "
            "final files were put back as they were before this run"
        ) from error


def main() -> int:
    if len(sys.argv) != 3:
        raise SystemExit("usage: package_release.py <binary> <asset-name>")

    binary = Path(sys.argv[1]).resolve()
    asset_name = sys.argv[2]
    if not binary.is_file():
        raise SystemExit(f"binary not found: {binary}")
    if Path(asset_name).name != asset_name:
        raise SystemExit("asset name must not contain a directory")

    output_dir = Path("dist")
    output_dir.mkdir(exist_ok=True)
    asset = output_dir / asset_name
    checksum = output_dir / f"{asset_name}.sha256"
    # Link-non-following: refuse directories and any symlink before mutating.
    ensure_replaceable_output(asset)
    ensure_replaceable_output(checksum)
    release_files = required_package_files(Path.cwd())
    version = version_file(Path.cwd())
    if asset_name.endswith(".zip"):
        write_archive = write_zip
    elif asset_name.endswith(".tar.gz"):
        write_archive = write_tar_gz
    else:
        raise SystemExit(f"unsupported archive type: {asset_name}")

    # Build both files in a private directory inside dist so that publishing is
    # a same-filesystem rename and a failure never touches the final names.
    work_dir = Path(tempfile.mkdtemp(prefix=f".{asset_name}.", suffix=".tmp", dir=output_dir))
    keep_work_dir = False
    try:
        new_asset = work_dir / asset_name
        new_checksum = work_dir / checksum.name
        try:
            with tempfile.TemporaryDirectory(prefix="oxid-package-") as temp_dir:
                staged_name = "oxid.exe" if binary.suffix == ".exe" else "oxid"
                staged = Path(temp_dir) / staged_name
                shutil.copyfile(binary, staged)
                version_path = Path(temp_dir) / "VERSION"
                version_path.write_bytes(version)
                files = [(staged, staged_name), (version_path, "VERSION")]
                for source, member in release_files:
                    if Path(member) in GUIDES:
                        guide = Path(temp_dir) / source.name
                        guide.write_bytes(guide_bytes(source, version.decode("ascii").strip()))
                        source = guide
                    files.append((source, member))
                if asset_name in TARGETS:
                    if staged_name != ("oxid.exe" if asset_name.endswith(".zip") else "oxid"):
                        raise ValueError("binary name does not match the release target")
                    requirements = Path(temp_dir) / "RUNTIME.json"
                    requirements.write_bytes(runtime_manifest(staged, asset_name))
                    files.append((requirements, requirements.name))
                write_archive(new_asset, files)
            with new_asset.open("rb") as archive:
                digest = hashlib.file_digest(archive, "sha256").hexdigest()
            new_checksum.write_text(f"{digest}  {asset_name}\n", encoding="utf-8")
        except (OSError, ValueError) as error:
            raise SystemExit(f"failed to package {asset_name}: {error}") from error
        try:
            publish([(new_asset, asset), (new_checksum, checksum)], work_dir)
        except PublishError as error:
            keep_work_dir = error.keep is not None
            raise SystemExit(str(error)) from error
    finally:
        if not keep_work_dir:
            shutil.rmtree(work_dir, ignore_errors=True)
    print(f"packaged {asset} ({digest})")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
