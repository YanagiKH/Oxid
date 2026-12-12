#!/usr/bin/env python3
"""Check native recurrent training against independent scalar predictions and gradients."""
import argparse
import math
from pathlib import Path
import struct
import tempfile
import zlib

from data_pipeline_verification import Verification, sha

APP = Path("apps/sequence-training")
SOURCES = (APP, "apps/cpu-training/tensor", "apps/cpu-training/checkpoint/storage")
INITIAL = (0.50, 0.24, 0.035, 0.015, 0.35, 0.09, 0.05, 0.55, 0.9, 0.04, 0.03, 0.8)
TRAIN = tuple(tuple(float((row >> t) & 1) for t in range(4)) for row in range(16))
VALIDATION = ((0.1, 0.9, 0.5, 0.3), (0.25, 0.5, 0.75, 1.0), (0.8, 0.6, 0.4, 0.2))


def predict(weights, series):
    a = b = 0.0
    for x in series:
        a, b = (max(0.0, x * weights[0] + weights[2] + a * weights[4] + b * weights[6]),
                max(0.0, x * weights[1] + weights[3] + a * weights[5] + b * weights[7]))
    return a * weights[8] + b * weights[10], a * weights[9] + b * weights[11]


def loss(weights, examples=TRAIN):
    errors = []
    for series in examples:
        predictions = predict(weights, series)
        for predicted, decay in zip(predictions, (0.25, 0.75)):
            target = sum(x * (1 - decay) * decay**i for i, x in enumerate(reversed(series)))
            errors.append((predicted - target)**2)
    return math.fsum(errors) / len(errors)


def checkpoint(path, updates):
    data = path.read_bytes()
    magic, count, mse, *weights, crc = struct.unpack("<8sQ13dI", data)
    if magic != b"OXRN0001" or count != updates or zlib.crc32(data[:-4]) != crc:
        raise ValueError("wrong checkpoint format, checksum or update count")
    if not all(map(math.isfinite, [mse, *weights])) or not math.isclose(
            mse, loss(weights), rel_tol=1e-10, abs_tol=1e-15):
        raise ValueError("saved loss disagrees with scalar predictions")
    return weights


def check_gradients(after):
    errors = []
    for index, weight in enumerate(INITIAL):
        plus, minus = list(INITIAL), list(INITIAL)
        plus[index] += 1e-6
        minus[index] -= 1e-6
        reference = (loss(plus) - loss(minus)) / 2e-6
        observed = (weight - after[index]) / 0.2
        if not math.isclose(reference, observed, rel_tol=1e-6, abs_tol=1e-9):
            raise ValueError(f"incorrect recurrent gradient for weight {index}")
        errors.append(abs(reference - observed))
    return errors


def replace(data, offset, value):
    body = data[:offset] + value + data[offset+len(value):-4]
    return body + struct.pack("<I", zlib.crc32(body))


def exercise(check, binary, label, first):
    directory = check.output / "runs" / label
    directory.mkdir(parents=True)

    def run(name, *args, status=0):
        result = check.command(label + "-" + name, [binary, *args], directory, status, native=True)
        if status and b"Checkpoint saved" in result.stdout:
            raise ValueError("failed command reported success")
        return result.stdout

    if b"STEPS" not in run("help", "--help"):
        raise ValueError("missing usage")
    run("one", 1, "one")
    one = directory / "one"
    errors = check_gradients(checkpoint(one, 1))
    summary = run("whole", 2000, "whole")
    whole = directory / "whole"
    trained = checkpoint(whole, 2000)
    measured = float(summary.split(b" = ")[-1])
    if not math.isclose(measured, loss(trained), rel_tol=0, abs_tol=1e-9):
        raise ValueError("printed loss does not match saved weights")
    if loss(trained) >= 1e-6 or loss(trained, VALIDATION) >= 1e-5:
        raise ValueError("training or held-out error is too high")
    before = whole.read_bytes()
    for index, series in enumerate(VALIDATION + TRAIN):
        readings = [round(x * 100) for x in series]
        output = run(f"predict-{index}", "predict", whole, *readings)
        fast, slow = output.splitlines()
        if not fast.startswith(b"Fast = ") or not slow.startswith(b"Slow = "):
            raise ValueError("missing predicted averages")
        for line, expected in zip((fast, slow), predict(trained, series)):
            observed = float(line.split(b" = ")[1])
            if not math.isclose(observed, expected * 100, rel_tol=1e-8, abs_tol=1e-10):
                raise ValueError("native prediction differs from independent calculation")
    for index, reading in enumerate(["-1", "101", "1.5", ""]):
        run(f"invalid-reading-{index}", "predict", whole, 0, 1, 2, reading, status=2)
    if whole.read_bytes() != before:
        raise ValueError("prediction changed the saved model")
    start = first or one
    saved = start.read_bytes()
    if run("resume", 1999, "resumed", start) != summary or (directory / "resumed").read_bytes() != whole.read_bytes():
        raise ValueError("resumed training differs from the uninterrupted run")
    run("existing", 1, start, status=1)
    if start.read_bytes() != saved:
        raise ValueError("existing checkpoint changed")
    invalid = {
        "truncated": saved[:-1], "extra": saved + b"!", "bad-crc": saved[:-1] + bytes([saved[-1] ^ 1]),
        "magic": replace(saved, 0, b"BAD!"), "overflow": replace(saved, 8, b"\xff" * 8),
        "zero-step": replace(saved, 8, bytes(8)), "bad-loss": replace(saved, 16, struct.pack("<d", -1.0)),
        "infinity": replace(saved, 24, struct.pack("<d", math.inf)),
        "nan": replace(saved, 112, struct.pack("<d", math.nan)),
    }
    for name, damaged in invalid.items():
        path = directory / name
        path.write_bytes(damaged)
        run(name, 1, "rejected", path, status=1)
        if path.read_bytes() != damaged or (directory / "rejected").exists():
            raise ValueError("failed restore changed files")
    run("invalid-model", "predict", "nan", 10, 20, 30, 40, status=1)
    run("missing", 1, "rejected", "absent", status=1)
    for index, count in enumerate(["0", "-1", "1000001", "1x", ""]):
        run(f"bad-count-{index}", count, "rejected", status=2)
    if (directory / "rejected").exists():
        raise ValueError("invalid arguments created a file")
    check.report["cases"].append({
        "name": label, "prediction_cases": len(VALIDATION + TRAIN), "gradient_absolute_errors": errors, "initial_loss": loss(INITIAL),
        "final_loss": loss(trained), "held_out_loss": loss(trained, VALIDATION),
        "resume_source": str(start), "checkpoint_sha256": sha(whole), "invalid_inputs": sorted(invalid),
    })
    return one


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("compilers", nargs="+", type=Path)
    parser.add_argument("--output", required=True, type=Path)
    parser.add_argument("--llvm-bin", required=True, type=Path)
    args = parser.parse_args()
    check = Verification(args, [Path(__file__).name, "data_pipeline_verification.py"],
                         SOURCES, "recurrent training with shared weights")
    try:
        first = None
        for index, compiler in enumerate(check.compilers):
            prefix = f"compiler-{index}"
            with tempfile.TemporaryDirectory() as scratch:
                check.snapshot(Path(scratch))
                project = Path(scratch) / APP
                check.command(prefix + "-lock", [compiler, "lock", "--offline"], project)
                builds = {}
                for profile in ("dev", "release"):
                    check.command(prefix + "-" + profile, [compiler, "build", "--frozen",
                                                             "--profile", profile], project)
                    builds[profile] = check.deploy(project / ".oxid/bin/sequence-training", prefix, profile)
            for profile, binary in builds.items():
                check.deployed(binary, prefix, profile)
                one = exercise(check, binary, prefix + "-" + profile, first)
                if first is None:
                    first = one
        check.finish()
    except BaseException as error:
        check.failed(error)
        raise
    print("Recurrent training verification passed")


if __name__ == "__main__":
    main()
