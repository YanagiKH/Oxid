"""Validate upgrade inputs and the two-checkpoint comparison independently."""
import io
import json
from pathlib import Path
import subprocess
import tarfile
import tempfile
import unittest
from unittest.mock import patch

import verify_streaming_upgrade as upgrade


def fixture(directory, version):
    directory.mkdir()
    archive = directory / "compiler-0-package.oxpkg.tar"
    with tarfile.open(archive, "w") as stream:
        member = tarfile.TarInfo("source/streaming-training/oxid.toml")
        body = f'[project]\nname = "streaming-training"\nversion = "{version}"\n'.encode()
        member.size = len(body)
        stream.addfile(member, io.BytesIO(body))
    binary = directory / "deployed/compiler-0-package/release/streaming-training"
    binary.parent.mkdir(parents=True)
    binary.write_text(version)
    manifest = {
        "target": "x86_64-unknown-linux-gnu", "status": "passed",
        "source_packages": [{"sha256": upgrade.sha(archive), "release_sha256": upgrade.sha(binary)}],
        "commands": [{"name": "compiler-0-package-" + key, "exit_status": 0}
                     for key in ("create", "verify", "extract", "check", "test", "build", "run")],
        "deployments": [{"case": "compiler-0-package", "profile": "release",
                         "source_removed": True, "sha256": upgrade.sha(binary)}],
    }
    (directory / "result.json").write_text(json.dumps(manifest))
    return archive, binary, manifest


class StreamingUpgrade(unittest.TestCase):
    def test_version_and_package_digest(self):
        with tempfile.TemporaryDirectory() as tmp:
            directory = Path(tmp) / "report"
            archive, binary, _ = fixture(directory, "0.1.0")
            self.assertEqual(upgrade.package(directory)[1]["version"], "0.1.0")
            original = binary.read_bytes()
            binary.write_bytes(b"replacement")
            with self.assertRaisesRegex(ValueError, "trainer changed"):
                upgrade.package(directory)
            binary.write_bytes(original)
            archive.write_bytes(b"other")
            with self.assertRaisesRegex(ValueError, "archive changed"):
                upgrade.package(directory)
        for invalid in ("", "dev", "1.0", "0.2.0-rc", "01.2.3", "1.0.0\n"):
            with self.subTest(version=invalid), self.assertRaises(ValueError):
                upgrade.version_tuple(invalid)

    def test_incomplete_reports_do_not_start_programs(self):
        with tempfile.TemporaryDirectory() as tmp:
            directory = Path(tmp) / "report"
            _, _, report = fixture(directory, "0.1.0")
            for change in ({"status": "running"}, {"commands": report["commands"][1:]},
                           {"commands": report["commands"] * 2}, {"deployments": []},
                           {"deployments": [dict(report["deployments"][0], source_removed=False)]},
                           {"source_packages": report["source_packages"] * 2}):
                (directory / "result.json").write_text(json.dumps(dict(report, **change)))
                with self.assertRaises(ValueError):
                    upgrade.package(directory)

    def test_identical_downgraded_or_mixed_target_inputs_rejected(self):
        with tempfile.TemporaryDirectory() as tmp:
            old, new = Path(tmp) / "old", Path(tmp) / "new"
            fixture(old, "0.2.0")
            _, _, report = fixture(new, "0.10.0")
            with patch.object(upgrade, "exercise", return_value={}) as execute:
                self.assertEqual(upgrade.verify(old, new)["current"]["version"], "0.10.0")
                with self.assertRaises(ValueError):
                    upgrade.verify(old, old)
                with self.assertRaises(ValueError):
                    upgrade.verify(new, old)
                (new / "result.json").write_text(json.dumps(dict(report, target="aarch64-unknown-linux-gnu")))
                with self.assertRaises(ValueError):
                    upgrade.verify(old, new)
                execute.assert_called_once()

    def test_mismatch_in_either_checkpoint_slot_is_fatal(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            _, old, _ = fixture(root / "old", "0.1.0")
            _, new, _ = fixture(root / "new", "0.2.0")
            for damaged in ("a", "b"):
                def fake_run(argv, **kwargs):
                    prefix = argv[-1]
                    for slot in ("a", "b"):
                        changed = prefix == "new" and slot == damaged
                        (root / (prefix + "." + slot)).write_bytes(b"changed" if changed else b"same")
                    return subprocess.CompletedProcess(argv, 0, stdout=b"", stderr=b"")

                with patch.object(upgrade.subprocess, "run", side_effect=fake_run), \
                        patch.object(upgrade.oracle, "check_summary"), \
                        self.assertRaisesRegex(ValueError, "uninterrupted checkpoints differ"):
                    upgrade.exercise(old, new, root)


if __name__ == "__main__":
    unittest.main()
