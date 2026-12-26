"""Check release selection, host identity and the order of upgrade verification."""
from copy import deepcopy
import hashlib
import os
from pathlib import Path
import subprocess
import tempfile
import unittest
from unittest.mock import patch

import verify_candidate_upgrade as upgrade


ASSET = "oxid-linux-x86_64.tar.gz"
COMMIT = "f" * 40
TAG = "v1.0.0-rc.1"


class CandidateUpgradeTests(unittest.TestCase):
    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.work = Path(directory.name)
        self.archive = self.work / ASSET
        self.archive.write_bytes(b"current")
        self.payload = {ASSET: b"previous", ASSET + ".sigstore.json": b"bundle",
                        ASSET + ".sha256": (hashlib.sha256(b"previous").hexdigest() + "  " + ASSET + "\n").encode()}
        self.release = {
            "id": 12, "tag_name": TAG, "draft": False, "prerelease": True, "published_at": "2026-01-01",
            "assets": [{"name": key, "size": len(value), "state": "uploaded",
                        "digest": "sha256:" + hashlib.sha256(value).hexdigest()}
                       for key, value in self.payload.items()],
        }

    def test_numbering_is_exact_and_contiguous(self):
        self.assertEqual(upgrade.predecessors(TAG), [])
        self.assertEqual(upgrade.predecessors("v1.0.0-rc.12"), ["v1.0.0-rc.11"])
        for tag in ("v1.0.0-rc.0", "v1.0.0-rc.01", "v1.0.0-rc.1+edited", "v1.0.1", "v1.0.0-rc.1\n"):
            with self.subTest(tag=tag), self.assertRaises(ValueError):
                upgrade.predecessors(tag)
        with patch.object(upgrade, "published_tags", return_value=[
                "v1.0.0-rc.10", "v1.0.0-rc.9", "v1.0.0-rc.2", "v0.9.0", "v1.1.0-rc.20"]):
            self.assertEqual(upgrade.predecessors("v1.0.0"), ["v1.0.0-rc.9", "v1.0.0-rc.10"])
        for tags in ([], [TAG], [TAG, "v1.0.0-rc.3"], [TAG, TAG]):
            with patch.object(upgrade, "published_tags", return_value=tags), self.assertRaises(ValueError):
                upgrade.predecessors("v1.0.0")

    def download(self, *args):
        self.assertEqual(args[:3], ("release", "download", TAG))
        self.assertIn(upgrade.provenance.REPOSITORY, args)
        path = Path(args[args.index("--dir") + 1])
        for name, data in self.payload.items():
            self.assertIn(name, args)
            (path / name).write_bytes(data)

    def test_download_and_signature_bind_exactly_the_prior_platform_version(self):
        with patch.object(upgrade, "github", self.download), \
                patch.object(upgrade, "api", side_effect=[self.release, {"sha": "a" * 40}]), \
                patch.object(upgrade.provenance, "verify_archive") as verify:
            archive, result = upgrade.release_inputs(TAG, ASSET, self.work / "old")
        self.assertEqual(result["release_id"], 12)
        self.assertEqual(result["sha256"], hashlib.sha256(b"previous").hexdigest())
        verify.assert_called_once_with(archive, "refs/tags/" + TAG, "a" * 40, None, None, result["sha256"])

    def test_reject_invalid_release_before_download(self):
        def missing(release):
            release["assets"].pop()

        def duplicate(release):
            release["assets"].append(release["assets"][0])

        for edit in (missing, duplicate, lambda r: r.update(draft=True), lambda r: r.update(prerelease=False),
                     lambda r: r.update(tag_name="v1.0.0"), lambda r: r.update(published_at=None),
                     lambda r: r["assets"][1].update(size=5000000), lambda r: r["assets"][0].update(digest=None),
                     lambda r: r["assets"][2].update(state="open")):
            release = deepcopy(self.release)
            edit(release)
            with self.subTest(edit=edit), patch.object(upgrade, "github") as gh, \
                    patch.object(upgrade, "api", side_effect=[release, {"sha": "a" * 40}]), \
                    self.assertRaises(ValueError):
                upgrade.release_inputs(TAG, ASSET, self.work / "bad")
            gh.assert_not_called()

    def test_swapped_download_cannot_reach_the_signature_verifier(self):
        for index, key in enumerate(self.payload):
            with patch.dict(self.payload, {key: b"changed"}), patch.object(upgrade, "github", self.download), \
                    patch.object(upgrade, "api", side_effect=[self.release, {"sha": "a" * 40}]), \
                    patch.object(upgrade.provenance, "verify_archive") as verifier, self.assertRaises(ValueError):
                upgrade.release_inputs(TAG, ASSET, self.work / str(index))
            verifier.assert_not_called()

    def test_matching_api_digest_still_requires_the_right_checksum_file(self):
        key = ASSET + ".sha256"
        checksum = ("0" * 64 + "  " + ASSET + "\n").encode()
        self.payload[key] = checksum
        item = next(record for record in self.release["assets"] if record["name"] == key)
        item.update(size=len(checksum), digest="sha256:" + hashlib.sha256(checksum).hexdigest())
        with patch.object(upgrade, "github", self.download), \
                patch.object(upgrade, "api", side_effect=[self.release, {"sha": "a" * 40}]), \
                patch.object(upgrade.provenance, "verify_archive") as verifier, \
                self.assertRaisesRegex(ValueError, "incorrect checksum"):
            upgrade.release_inputs(TAG, ASSET, self.work / "bad-checksum")
        verifier.assert_not_called()

    def test_host_and_manifest_must_match_before_looking_up_candidates(self):
        with patch.object(upgrade.install, "host_asset", return_value="oxid-windows-x86_64.zip"), \
                patch.object(upgrade.install, "load_package_version", return_value="1.0.0"), \
                patch.object(upgrade, "published_tags") as tags, \
                patch.object(upgrade.provenance, "verify_archive") as verifier:
            with self.assertRaisesRegex(ValueError, "running host"):
                upgrade.verify(self.archive, "refs/tags/v1.0.0", COMMIT)
            with self.assertRaisesRegex(ValueError, "Cargo.toml"):
                upgrade.verify(self.archive, "refs/tags/" + TAG, COMMIT)
        verifier.assert_not_called()
        tags.assert_not_called()

    def verify(self, relation, exercise, load=None):
        def baseline(tag, asset, folder):
            folder.mkdir()
            path = folder / asset
            path.write_bytes(b"old")
            return path, {"tag": tag, "commit": tag[-1] * 40, "sha256": upgrade.provenance.digest_for(path)}

        with patch.object(upgrade.install, "host_asset", return_value=ASSET), \
                patch.object(upgrade.install, "load_package_version", return_value="1.0.0"), \
                patch.object(upgrade, "published_tags", return_value=[TAG, "v1.0.0-rc.2"]), \
                patch.object(upgrade.provenance, "verify_archive") as current, \
                patch.object(upgrade, "release_inputs", side_effect=load or baseline), \
                patch.object(upgrade, "api", side_effect=relation), \
                patch.object(upgrade, "exercise", side_effect=exercise):
            result = upgrade.verify(self.archive, "refs/tags/v1.0.0", COMMIT)
            current.assert_called_once()
            return result

    @staticmethod
    def ancestor(path):
        base = {"sha": path.split("/")[1].split("...")[0]}
        return {"status": "ahead", "base_commit": base, "merge_base_commit": base}

    def test_both_predecessors_have_to_upgrade(self):
        versions = []
        result = self.verify(self.ancestor, lambda archive, old, version: versions.append(version))
        self.assertEqual(versions, ["1.0.0-rc.1", "1.0.0-rc.2"])
        self.assertEqual([entry["tag"] for entry in result["upgrades"]], ["v"+v for v in versions])
        with self.assertRaises(subprocess.CalledProcessError):
            self.verify(self.ancestor, subprocess.CalledProcessError(1, "installer"))

    def test_wrong_ancestry_or_signature_cannot_execute_an_installer(self):
        checked = []

        def different_branch(path):
            checked.append(path)
            result = self.ancestor(path)
            if len(checked) == 2:
                result["status"] = "diverged"
            return result

        with self.assertRaises(ValueError):
            self.verify(different_branch, self.fail)
        self.assertEqual(checked, [f"compare/{'2'*40}...{COMMIT}?per_page=1",
                                   f"compare/{'1'*40}...{'2'*40}?per_page=1"])
        with self.assertRaisesRegex(ValueError, "signature"):
            self.verify(self.ancestor, self.fail, ValueError("bad signature"))

    def test_upgrade_cannot_change_either_archive(self):
        for index in (0, 1):
            with self.assertRaisesRegex(ValueError, "changed during upgrade"):
                self.verify(self.ancestor, lambda *args: args[index].write_bytes(b"other"))

    def test_workflow_credentials_stay_outside_the_installation_test(self):
        with patch.dict(os.environ, GH_TOKEN="hidden", GITHUB_TOKEN="hidden", ACTIONS_RUNTIME_TOKEN="hidden"), \
                patch.object(subprocess, "run") as run:
            upgrade.exercise(self.archive, Path("previous") / ASSET, TAG[1:])
        self.assertFalse(set(run.call_args.kwargs["env"]) & {"GH_TOKEN", "GITHUB_TOKEN", "ACTIONS_RUNTIME_TOKEN"})
        self.assertTrue(run.call_args.kwargs["check"])
        self.assertEqual(run.call_args.args[0][-1], TAG[1:])

    def test_workflow_runs_on_each_package_host_before_upload(self):
        workflow = (upgrade.ROOT.parent / ".github/workflows/release.yml").read_text()
        block = workflow.split("\n  package:\n")[1].split("\n  verify-dry-run-distribution:")[0]
        self.assertEqual(block.count("scripts/verify_candidate_upgrade.py"), 1)
        checks = block.split("- name: Check signed candidate upgrades and rollback")[1].split(
            "- name: Upload release asset")[0]
        self.assertIn('scripts/verify_candidate_upgrade.py "dist/${{ matrix.asset }}"', checks)
        self.assertEqual(checks.count("github.ref == 'refs/tags/v1.0.0' || startsWith(github.ref, 'refs/tags/v1.0.0-rc.')"), 2)
        self.assertIn("if-no-files-found: error", checks)
        self.assertNotIn("continue-on-error", checks)
        self.assertLess(block.index("scripts/verify_candidate_upgrade.py"), block.index("- name: Upload release asset"))
