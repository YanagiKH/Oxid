#!/usr/bin/env python3
"""Exercise rollback from an older release built locally on the target host."""
from __future__ import annotations

import argparse
import os
from pathlib import Path
import subprocess
import sys
import tempfile

import verify_release_install as install


# Linux ARM64 was added after v0.9.0. These pins identify release sources,
# never a published binary or a substitute for an existing release asset.
SOURCES = {
    "0.8.0": "4ebbfffc4c197b146ba4c32beafd2f5b000e4d03",
    "0.9.0": "7e681d25fa58828b817d66a8701a6913a7158932",
}
ORIGIN = "https://github.com/YanagiKH/Oxid.git"


def previous_source(candidate: str) -> str:
    core = install.version_core(candidate)
    older = [v for v in SOURCES if install.version_core(v) < core]
    if not older:
        raise ValueError(f"no earlier pinned release source for {candidate}")
    return max(older, key=install.version_core)


def build_previous(work: Path, version: str, asset: str) -> Path:
    commit = SOURCES[version]
    source = work / "source"
    source.mkdir()
    # Keep the earlier build independent of the candidate's Cargo artifacts.
    allowed = {"PATH", "HOME", "LANG", "LC_ALL", "RUSTUP_HOME", "CARGO_HOME", "RUSTUP_TOOLCHAIN",
               "CARGO_BUILD_JOBS", "TMPDIR", "HTTPS_PROXY", "HTTP_PROXY", "NO_PROXY", "SSL_CERT_FILE"}
    environment = {key: value for key, value in os.environ.items() if key in allowed}
    environment.update(CARGO_TARGET_DIR=str(work / "build"), GIT_NO_REPLACE_OBJECTS="1",
                       GIT_TERMINAL_PROMPT="0")

    def run(*args: str, timeout: int = 120) -> bytes:
        return subprocess.run(args, check=True, cwd=source, env=environment,
                              stdout=subprocess.PIPE, timeout=timeout).stdout

    run("git", "init", "--quiet")
    run("git", "fetch", "--quiet", "--depth=1", "--no-tags", ORIGIN, f"refs/tags/v{version}")
    if run("git", "rev-parse", "FETCH_HEAD^{commit}").strip() != commit.encode("ascii"):
        raise ValueError(f"release tag v{version} differs from its pinned commit")
    run("git", "checkout", "--quiet", "--detach", commit)
    if install.load_package_version(source / "Cargo.toml") != version:
        raise ValueError(f"release source does not declare Oxid {version}")
    print(f"Building upgrade baseline Oxid {version} from source commit {commit}", flush=True)
    run("cargo", "build", "--locked", "--release", timeout=600)
    binary = work / "build/release/oxid"
    if install.version_core(version) >= (0, 9, 0):
        run(str(binary), "bootstrap")
    run(sys.executable, "-B", "scripts/package_release.py", str(binary), asset)
    archive = source / "dist" / asset
    if install.archived_executable_digest(archive) != install.digest(binary):
        raise ValueError("rollback archive does not contain the rebuilt compiler")
    return archive


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    candidate = parser.add_mutually_exclusive_group(required=True)
    candidate.add_argument("--binary", type=Path)
    candidate.add_argument("--archive", type=Path)
    args = parser.parse_args()
    try:
        asset = install.host_asset()
        if not asset.startswith("oxid-linux-"):
            raise ValueError("source upgrade verification requires Linux x86_64 or ARM64")
        path = (args.archive or args.binary).resolve(strict=True)
        if args.archive and path.name != asset:
            raise ValueError(f"expected the release archive for this host, {asset}")
        version = previous_source(install.load_package_version())
        with tempfile.TemporaryDirectory(prefix="oxid-source-upgrade-") as directory:
            previous = build_previous(Path(directory), version, asset), version
            if args.archive:
                install.verify(path, previous)
            else:
                install.verify_binary(path, previous)
    except (OSError, ValueError, subprocess.SubprocessError) as error:
        print(f"Source upgrade verification failed: {error}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
