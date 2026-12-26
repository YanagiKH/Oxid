#!/usr/bin/env python3
"""Exercise an upgrade and rollback between two trusted streaming trainer builds."""
import argparse
import hashlib
import json
from pathlib import Path
import re
import shutil
import subprocess
import tarfile
import tempfile
import tomllib

from data_pipeline_verification import native_limits, sha
import streaming_training_oracle as oracle


def require(condition, message):
    if not condition:
        raise ValueError(message)


def version_tuple(version):
    require(isinstance(version, str) and re.fullmatch(r"(?:0|[1-9][0-9]*)(?:\.(?:0|[1-9][0-9]*)){2}", version),
            "expected a numeric application version")
    return tuple(map(int, version.split(".")))


def package(directory):
    """Use only the fixed local paths of a completed single-compiler run."""
    report = json.loads((directory / "result.json").read_bytes())
    require(report["status"] == "passed" and len(report["source_packages"]) == 1,
            "expected one successful streaming training verification")
    for operation in ("create", "verify", "extract", "check", "test", "build", "run"):
        matched = [row for row in report["commands"] if row["name"] == "compiler-0-package-" + operation]
        require(len(matched) == 1 and matched[0]["exit_status"] == 0, "missing package check: " + operation)
    pin = report["source_packages"][0]
    source = directory / "compiler-0-package.oxpkg.tar"
    binary = directory / "deployed/compiler-0-package/release/streaming-training"
    require(source.is_file() and not source.is_symlink() and sha(source) == pin["sha256"],
            "source archive changed")
    require(binary.is_file() and not binary.is_symlink() and sha(binary) == pin["release_sha256"],
            "trainer changed")
    shipped = [row for row in report["deployments"] if row["case"] == "compiler-0-package"]
    require(len(shipped) == 1 and shipped[0]["profile"] == "release" and shipped[0]["source_removed"] is True
            and shipped[0]["sha256"] == pin["release_sha256"], "missing standalone trainer check")
    with tarfile.open(source) as archive:
        manifests = [m for m in archive if m.name == "source/streaming-training/oxid.toml"]
        require(len(manifests) == 1 and manifests[0].isfile() and manifests[0].size <= 65536,
                "missing or ambiguous trainer manifest")
        with archive.extractfile(manifests[0]) as stream:
            project = tomllib.load(stream)["project"]
    require(project["name"] == "streaming-training", "wrong application")
    version_tuple(project["version"])
    return binary, {"version": project["version"], "archive_sha256": pin["sha256"],
                    "binary_sha256": pin["release_sha256"], "target": report["target"],
                    "verification_sha256": sha(directory / "result.json")}


def exercise(previous, current, work):
    rows = oracle.SHUFFLE_ROWS * 2
    selected = rows[3:]
    source = work / "train.oxds"
    source.write_bytes(oracle.encode(rows))
    validation = work / "validation.oxds"
    validation.write_bytes(oracle.encode(oracle.SAMPLE))
    history = []
    active = work / "streaming-training"

    def slots(prefix):
        return tuple((work / (prefix + "." + suffix)).read_bytes() for suffix in ("a", "b"))

    def run(binary, label, args, status=0):
        stage = work / "installing"
        shutil.copyfile(binary, stage)
        stage.chmod(0o700)
        stage.replace(active)
        result = subprocess.run([active, *args], cwd=work, env={}, stdin=subprocess.DEVNULL,
                                capture_output=True, timeout=90, preexec_fn=native_limits)
        require(result.returncode == status and not result.stderr, label + ": unexpected trainer exit")
        history.append({"name": label, "args": args, "binary_sha256": sha(active),
                        "status": result.returncode, "stdout": result.stdout.decode("utf-8")})
        return result.stdout

    def train(binary, label, epochs, prefix, resume=False, status=0):
        flags = ["--prefetch"] if binary == current else []
        args = [source.name, str(epochs), "7", "3", "--shuffle", "42", *flags,
                "--resume" if resume else "--checkpoint", prefix]
        return run(binary, label, args, status)

    def evaluate(binary, label, epochs):
        before = slots("shared")
        output = run(binary, label, ["--evaluate", "shared", validation.name, "4"])
        oracle.check_evaluation(output, selected, epochs, 7, 42, oracle.SAMPLE)
        require(before == slots("shared"), label + ": evaluation modified the model")
        return output

    for name, binary in (("old", previous), ("new", current)):
        result = train(binary, name + "-baseline", 4, name)
        oracle.check_summary(result, selected, 4, 7, 42)
    require(slots("new") == slots("old"), "uninterrupted checkpoints differ across versions")
    train(previous, "install", 1, "shared")
    require(evaluate(previous, "initial", 1) == evaluate(current, "read-old", 1),
            "new trainer misread old model")
    train(current, "upgrade", 2, "shared", True)
    require(evaluate(current, "upgraded", 3) == evaluate(previous, "read-new", 3),
            "old trainer misread new model")
    saved = slots("shared")
    changed = list(rows)
    changed[-1] = (0.0, 0.0, 0.0)
    source.write_bytes(oracle.encode(changed))
    train(previous, "refuse-changed-input", 1, "shared", True, 1)
    require(slots("shared") == saved, "rejected resume changed checkpoints")
    source.write_bytes(oracle.encode(rows))
    train(previous, "rollback", 1, "shared", True)
    require(slots("shared") == slots("old"), "rollback changed parameters, update count or shuffle state")
    evaluate(current, "read-after-rollback", 4)
    return {"dataset_sha256": sha(source), "validation_sha256": sha(validation),
            "checkpoint_sha256": [hashlib.sha256(b).hexdigest() for b in slots("shared")],
            "commands": history}


def verify(previous, current):
    old, first = package(previous)
    new, second = package(current)
    require(first["target"] == second["target"], "different native targets")
    require(version_tuple(first["version"]) < version_tuple(second["version"]),
            "expected a newer trainer version")
    require(first["binary_sha256"] != second["binary_sha256"], "expected two different trainer binaries")
    with tempfile.TemporaryDirectory(prefix="oxid-training-upgrade-") as directory:
        result = exercise(old, new, Path(directory))
    require(sha(old) == first["binary_sha256"] and sha(new) == second["binary_sha256"],
            "trainer changed during verification")
    return {"status": "passed", "previous": first, "current": second, **result}


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("previous", type=Path, help="trusted verification output for the older package")
    parser.add_argument("current", type=Path, help="trusted verification output for the newer package")
    parser.add_argument("--output", type=Path, required=True)
    args = parser.parse_args()
    try:
        receipt = verify(args.previous.resolve(strict=True), args.current.resolve(strict=True))
        with args.output.open("x", encoding="utf-8") as output:
            json.dump(receipt, output, indent=2)
            output.write("\n")
    except (OSError, ValueError, KeyError, TypeError, tarfile.TarError, subprocess.SubprocessError) as exc:
        parser.exit(1, f"Training upgrade verification failed: {exc}\n")
    print("Upgrade and rollback preserved both checkpoints.")
