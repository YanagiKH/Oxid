#!/usr/bin/env python3
"""Exercise the host installer against signed, consecutive v1.0 release candidates."""
from __future__ import annotations

import argparse
import json
import os
from pathlib import Path
import re
import subprocess
import sys
import tempfile

import verify_release_install as install
import verify_release_provenance as provenance


RC = re.compile(r"v1\.0\.0-rc\.([1-9][0-9]*)")
ROOT = Path(__file__).resolve().parent
SIDECARS = {"": 128 * 1024 * 1024, ".sha256": 256, ".sigstore.json": 4 * 1024 * 1024}


def require(condition, message):
    if not condition:
        raise ValueError(message)


def github(*args):
    return subprocess.run(["gh", *args], stdout=subprocess.PIPE, check=True,
                          timeout=180, env=dict(os.environ, GH_HOST="github.com")).stdout


def api(path):
    return json.loads(github("api", f"repos/{provenance.REPOSITORY}/{path}"))


def published_tags():
    result = github("api", "--paginate", f"repos/{provenance.REPOSITORY}/releases?per_page=100",
                    "--jq", ".[] | select(.draft == false) | .tag_name")
    return result.decode("utf-8").splitlines()


def predecessors(tag):
    match = RC.fullmatch(tag)
    if match:
        number = int(match[1])
        return [] if number == 1 else [f"v1.0.0-rc.{number - 1}"]
    require(tag == "v1.0.0", "expected v1.0.0 or v1.0.0-rc.N")
    numbers = sorted(int(m[1]) for name in published_tags() if (m := RC.fullmatch(name)))
    require(len(numbers) >= 2 and numbers[-2] + 1 == numbers[-1],
            "the latest two published release candidates must be consecutive")
    return [f"v1.0.0-rc.{n}" for n in numbers[-2:]]


def release_inputs(tag, asset, destination):
    require(RC.fullmatch(tag) and asset in provenance.ASSETS, "invalid candidate or platform")
    release = api(f"releases/tags/{tag}")
    require(release["tag_name"] == tag and release["draft"] is False
            and release["prerelease"] is True and release["published_at"],
            f"{tag} must be a published prerelease")
    commit = api(f"commits/{tag}")["sha"]
    source_ref, commit = provenance.source_identity("refs/tags/" + tag, commit)
    names = [asset + suffix for suffix in SIDECARS]
    entries = [item for item in release["assets"] if item["name"] in names]
    require(sorted(item["name"] for item in entries) == sorted(names),
            f"missing or duplicated {asset} files on {tag}")
    for entry in entries:
        size = entry["size"]
        require(entry["state"] == "uploaded" and type(size) is int
                and 0 < size <= SIDECARS[entry["name"][len(asset):]]
                and re.fullmatch(r"sha256:[a-f0-9]{64}", entry.get("digest") or ""),
                f"invalid release asset metadata on {tag}")

    destination.mkdir()
    patterns = [value for name in names for value in ("--pattern", name)]
    github("release", "download", tag, "--repo", provenance.REPOSITORY, "--dir", str(destination),
           *patterns)
    for entry in entries:
        path = destination / entry["name"]
        require(not path.is_symlink() and path.is_file() and path.stat().st_size == entry["size"]
                and entry["digest"] == "sha256:" + provenance.digest_for(path),
                f"{tag} asset changed during download")
    archive = destination / asset
    digest = provenance.digest_for(archive)
    expected = f"{digest}  {asset}\n".encode("ascii")
    require((destination / (asset + ".sha256")).read_bytes() in
            (expected, expected.replace(b"\n", b"\r\n")), f"incorrect checksum for {tag}")
    provenance.verify_archive(archive, source_ref, commit, None, None, digest)
    return archive, {"tag": tag, "commit": commit, "sha256": digest,
                     "release_id": release["id"], "asset": asset}


def exercise(current, previous, version):
    # Keep the workflow's GitHub credentials outside the installation tests.
    env = {key: value for key, value in install.clean_environment().items()
           if not key.upper().startswith(("GH_", "GITHUB_", "ACTIONS_"))}
    subprocess.run(
        [sys.executable, "-B", str(ROOT / "verify_release_install.py"), str(current),
         "--previous-archive", str(previous), "--previous-version", version],
        env=env, timeout=900, check=True,
    )


def verify(archive, ref, commit):
    tag = ref.removeprefix("refs/tags/")
    require(ref == "refs/tags/" + tag and tag == "v" + install.load_package_version(),
            "release tag and Cargo.toml version must match")
    provenance.source_identity(ref, commit)
    require(archive.name == install.host_asset() and not archive.is_symlink() and archive.is_file(),
            "expected a regular archive for the running host")
    digest = provenance.digest_for(archive)
    provenance.verify_archive(archive, ref, commit, None, None, digest)
    report = {"schema_version": 1, "repository": provenance.REPOSITORY, "tag": tag,
              "commit": commit, "asset": archive.name, "sha256": digest, "upgrades": []}
    with tempfile.TemporaryDirectory(prefix="oxid-rc-") as directory:
        # Verify the complete chain before executing an older compiler.
        baselines = [release_inputs(previous, archive.name, Path(directory) / previous)
                     for previous in predecessors(tag)]
        descendant = commit
        for _, record in reversed(baselines):
            ancestor = record["commit"]
            require(ancestor != descendant, "candidate and baseline use the same commit")
            comparison = api(f"compare/{ancestor}...{descendant}?per_page=1")
            require(comparison["status"] == "ahead" and comparison["base_commit"]["sha"] == ancestor
                    and comparison["merge_base_commit"]["sha"] == ancestor,
                    "the previous release candidate must be an ancestor of this build")
            descendant = ancestor
        for old, record in baselines:
            exercise(archive, old, record["tag"][1:])
            require(provenance.digest_for(archive) == digest and provenance.digest_for(old) == record["sha256"],
                    "archive changed during upgrade verification")
            report["upgrades"].append(record)
    return report


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("archive", type=Path)
    parser.add_argument("--report", type=Path, required=True)
    args = parser.parse_args()
    try:
        report = verify(args.archive, os.environ["GITHUB_REF"], os.environ["GITHUB_SHA"])
        provenance.write_report(args.report, report)
        print(f"Verified {len(report['upgrades'])} prior candidates for {report['tag']} on {report['asset']}")
    except (ValueError, OSError, KeyError, TypeError, subprocess.SubprocessError) as error:
        print(f"Candidate upgrade verification failed: {error}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
