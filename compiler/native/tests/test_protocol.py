#!/usr/bin/env python3
"""Host-driver protocol controls. No fake performs Oxid semantics."""
from __future__ import annotations

import hashlib
import importlib.util
import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

SPEC = importlib.util.spec_from_file_location("scalar_compiler_build", Path(__file__).resolve().parents[1] / "build.py")
build_driver = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(build_driver)
MODULE = build_driver.PREFIX + b"define i32 @main() { ret i32 0 }\n" + build_driver.SUFFIX


REBUILD_SPEC = importlib.util.spec_from_file_location("scalar_rebuild", Path(__file__).resolve().parents[1] / "rebuild.py")
kit = importlib.util.module_from_spec(REBUILD_SPEC)
REBUILD_SPEC.loader.exec_module(kit)


class OfflineKit(unittest.TestCase):
    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.root = Path(directory.name) / "unpacked"
        self.work = self.root.parent / "stage"
        self.manifest = self.root / kit.PROJECT / "manifest.json"
        self.files = {}
        for name in ("bin/oxid-scalar-compiler", "build.py", "rebuild.py", "runtime.c", "oxid.toml", "src/main.ox"):
            path = self.root / kit.PROJECT / name
            path.parent.mkdir(parents=True, exist_ok=True)
            data = (Path(__file__).resolve().parents[1] / name).read_bytes() if name == "build.py" else b"input"
            path.write_bytes(data)
            self.files[path.relative_to(self.root).as_posix()] = hashlib.sha256(data).hexdigest()
        self.write_manifest()

    def write_manifest(self):
        self.manifest.write_text(json.dumps({"target": "other-host", "compiler": kit.SEED.as_posix(),
                                             "files": self.files}), encoding="ascii")

    def test_stage_only_listed_files(self):
        (self.manifest.parent / "src/extra.ox").write_bytes(b"extra")
        self.assertEqual(kit.stage_kit(self.root, self.work), "other-host")
        staged = {p.relative_to(self.work).as_posix() for p in self.work.rglob("*") if p.is_file()}
        self.assertEqual(staged, self.files.keys())
        self.assertTrue(os.access(self.work / kit.SEED, os.X_OK))

    def test_reject_bad_paths(self):
        for index, name in enumerate(("", ".", "/input", "../input", "src/../input", "src//input", "src\\input")):
            with self.subTest(name=name):
                self.files[name] = ""
                self.write_manifest()
                with self.assertRaisesRegex(ValueError, "invalid compiler kit path"):
                    kit.stage_kit(self.root, self.root.parent / f"stage-{index}")
                del self.files[name]

    def test_reject_duplicate_fields(self):
        self.manifest.write_text('{"files": {}, "files": {}}')
        with self.assertRaisesRegex(ValueError, "duplicate manifest field"):
            kit.stage_kit(self.root, self.work)

    def test_reject_missing_seed(self):
        del self.files[kit.SEED.as_posix()]
        self.write_manifest()
        with self.assertRaisesRegex(ValueError, "missing compiler kit inputs"):
            kit.stage_kit(self.root, self.work)

    def test_reject_missing_project_manifest(self):
        del self.files[(kit.PROJECT / "oxid.toml").as_posix()]
        self.write_manifest()
        with self.assertRaisesRegex(ValueError, "missing compiler kit inputs"):
            kit.stage_kit(self.root, self.work)

    def test_reject_changed_project_manifest(self):
        (self.manifest.parent / "oxid.toml").write_bytes(b"changed")
        with self.assertRaisesRegex(ValueError, "checksum mismatch"):
            kit.stage_kit(self.root, self.work)

    def test_reject_changed_seed(self):
        (self.root / kit.SEED).write_bytes(b"changed")
        with self.assertRaisesRegex(ValueError, "checksum mismatch"):
            kit.stage_kit(self.root, self.work)

    @unittest.skipIf(os.name == "nt", "directory symlinks require privileges on Windows")
    def test_reject_linked_source_directory(self):
        source = self.manifest.parent / "src"
        other = self.root.parent / "other"
        source.rename(other)
        source.symlink_to(other, target_is_directory=True)
        with self.assertRaisesRegex(ValueError, "symbolic link"):
            kit.stage_kit(self.root, self.work)

    def test_reject_wrong_host_before_starting_seed(self):
        with self.assertRaisesRegex(ValueError, "does not match this host|requires Linux or macOS"):
            kit.rebuild(self.root, self.root / "absent-clang", self.work)
        self.assertFalse(self.work.exists())
        self.assertEqual(list(self.root.parent.iterdir()), [self.root])

    def test_preserve_existing_output(self):
        self.work.write_bytes(b"existing")
        with self.assertRaisesRegex(ValueError, "already exists"):
            kit.rebuild(self.root, self.root / "absent-clang", self.work)
        self.assertEqual(self.work.read_bytes(), b"existing")


class Protocol(unittest.TestCase):
    def result(self, stdout=MODULE, stderr=b"", status=0):
        return subprocess.CompletedProcess(["compiler", "input.ox"], status, stdout, stderr)

    def test_exact_complete_success(self):
        self.assertEqual(build_driver.module_from_result(self.result()), MODULE)

    def test_module_target_must_match_the_requested_target(self):
        arm = build_driver.module_prefix(build_driver.ARM64_TARGET) + MODULE[len(build_driver.PREFIX):]
        self.assertEqual(build_driver.module_from_result(self.result(stdout=arm), build_driver.ARM64_TARGET), arm)
        with self.assertRaisesRegex(build_driver.BuildError, "target mismatch"):
            build_driver.module_from_result(self.result(stdout=arm), build_driver.DEFAULT_TARGET)

    def test_module_entry_mode_must_match_the_requested_mode(self):
        prefix = build_driver.module_prefix(build_driver.DEFAULT_TARGET, "process")
        process = prefix + MODULE[len(build_driver.PREFIX):]
        self.assertEqual(build_driver.module_from_result(self.result(stdout=process), entry_mode="process"), process)
        for data, requested in ((MODULE, "process"), (process, "result")):
            with self.subTest(requested=requested):
                with self.assertRaisesRegex(build_driver.BuildError, "entry mode mismatch"):
                    build_driver.module_from_result(self.result(stdout=data), entry_mode=requested)

    def test_no_return_value_banner_or_diagnostic_is_stripped(self):
        for data in (MODULE + b"0\n", b"0\n" + MODULE, b"diagnostic\n" + MODULE,
                     MODULE + b"diagnostic\n", MODULE[:-1], build_driver.PREFIX,
                     MODULE + MODULE, b"", MODULE.replace(b"ret i32", b"\x00ret i32")):
            with self.subTest(data=data):
                with self.assertRaises(build_driver.BuildError):
                    build_driver.module_from_result(self.result(stdout=data))

    def test_partial_output_failed_status_or_diagnostics_never_succeeds(self):
        for result in (self.result(status=65), self.result(status=74),
                       self.result(stderr=b"error\n"), self.result(stdout=build_driver.PREFIX, status=74)):
            with self.assertRaises(build_driver.BuildError):
                build_driver.module_from_result(result)

    def test_failed_compiler_location_is_forwarded_as_printable_text(self):
        diagnostic = b"nested.ox:2:3: error: invalid \x1bOxid source\n"
        with self.assertRaises(build_driver.BuildError) as failure:
            build_driver.module_from_result(self.result(stdout=b"", stderr=diagnostic, status=65))
        self.assertEqual(str(failure.exception), "compiler failed with status 65\n"
                         "nested.ox:2:3: error: invalid  Oxid source")

    def script(self, root, name, body):
        path = root / name
        path.write_text("#!/usr/bin/env python3\n" + body)
        path.chmod(0o700)
        return path

    def inputs(self, root):
        source = root / "input.ox"
        source.write_text("fn main()->i32{return 42;}")
        runtime = root / "runtime.c"
        runtime.write_text("/* protocol-only fixture; never used for semantic acceptance */\n")
        target = build_driver.host_target()
        module = build_driver.module_prefix(target) + MODULE[len(build_driver.PREFIX):]
        compiler = self.script(root, "compiler", "import sys\nsys.stdout.buffer.write(" + repr(module) + ")\n")
        clang = self.script(root, "clang", "raise SystemExit(19)\n")
        return compiler, source, clang, runtime

    def test_existing_file_and_symlink_are_preserved_before_compiler_invocation(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            compiler, source, clang, runtime = self.inputs(root)
            destination = root / "output"
            destination.write_bytes(b"keep\x00bytes")
            for _ in range(2):
                before = destination.lstat()
                with self.assertRaisesRegex(build_driver.BuildError, "already exists"):
                    build_driver.build(compiler, source, clang, runtime, destination, "dev")
                self.assertEqual(destination.lstat().st_ino, before.st_ino)
                self.assertEqual(destination.read_bytes(), b"keep\x00bytes")
            destination.unlink()
            destination.symlink_to(root / "absent")
            with self.assertRaisesRegex(build_driver.BuildError, "already exists"):
                build_driver.build(compiler, source, clang, runtime, destination, "dev")
            self.assertTrue(destination.is_symlink())
            self.assertFalse((root / "absent").exists())

    def test_clang_failure_creates_no_published_output(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            compiler, source, clang, runtime = self.inputs(root)
            destination = root / "output"
            with self.assertRaisesRegex(build_driver.BuildError, "Clang rejected"):
                build_driver.build(compiler, source, clang, runtime, destination, "release")
            self.assertFalse(os.path.lexists(destination))
            self.assertFalse(list(root.glob(".oxid-scalar-build-*")))

    def test_rejected_stream_never_reaches_publication(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            _, source, clang, runtime = self.inputs(root)
            streams = ((MODULE + b"0\n", b"", 0),
                       (MODULE, b"diagnostic\n", 0),
                       (build_driver.PREFIX, b"", 74),
                       (b"", b"", 65))
            for index, (stdout, stderr, status) in enumerate(streams):
                compiler = self.script(root, "compiler-" + str(index),
                    "import sys\nsys.stdout.buffer.write(" + repr(stdout) + ")\n"
                    "sys.stderr.buffer.write(" + repr(stderr) + ")\n"
                    "raise SystemExit(" + str(status) + ")\n")
                destination = root / ("output-" + str(index))
                with self.assertRaises(build_driver.BuildError):
                    build_driver.build(compiler, source, clang, runtime, destination, "dev")
                self.assertFalse(os.path.lexists(destination))
                self.assertFalse(list(root.glob(".oxid-scalar-build-*")))

    def test_output_created_during_link_is_not_replaced(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            compiler, source, _, runtime = self.inputs(root)
            destination = root / "output"
            clang = self.script(root, "race-clang", "from pathlib import Path\nimport sys\n"
                "p=Path(sys.argv[sys.argv.index('-o')+1]);p.write_bytes(b'executable');p.chmod(0o700)\n"
                f"Path({str(destination)!r}).write_bytes(b'raced')\n")
            with self.assertRaisesRegex(build_driver.BuildError, "appeared"):
                build_driver.build(compiler, source, clang, runtime, destination, "dev")
            self.assertEqual(destination.read_bytes(), b"raced")


if __name__ == "__main__":
    unittest.main()
