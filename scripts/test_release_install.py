"""Regression tests for choosing an offline upgrade baseline."""
import hashlib
import io
from pathlib import Path
import re
import stat
import tarfile
import tempfile
import zipfile
import unittest
from unittest.mock import patch

import package_release
import verify_release_install as installer
import verify_source_upgrade as upgrade


class SourceUpgradeTests(unittest.TestCase):
    def test_latest_strictly_older_source(self):
        self.assertEqual(upgrade.previous_source("0.9.0"), "0.8.0")
        self.assertEqual(upgrade.previous_source("1.0.0-rc.1"), "0.9.0")
        self.assertEqual(upgrade.previous_source("1.0.0"), "0.9.0")
        with self.assertRaisesRegex(ValueError, "no earlier"):
            upgrade.previous_source("0.8.0")

    def test_changed_tag_is_rejected_before_checkout_or_build(self):
        with tempfile.TemporaryDirectory() as work, patch.object(upgrade.subprocess, "run") as run:
            run.return_value.stdout = b"0" * 40 + b"\n"
            with self.assertRaisesRegex(ValueError, "pinned commit"):
                upgrade.build_previous(Path(work), "0.8.0", "oxid-linux-aarch64.tar.gz")
        commands = [call.args[0][:2] for call in run.call_args_list]
        self.assertEqual(commands, [("git", "init"), ("git", "fetch"), ("git", "rev-parse")])

    def test_arm64_checks_fresh_install_and_source_rollback_before_signing(self):
        workflows = installer.ROOT / ".github/workflows"
        arm = (workflows / "ci.yml").read_text().split("\n  linux-arm64-native:\n", 1)[1]
        self.assertLess(arm.index("scripts/verify_release_install.py --binary target/release/oxid --published-previous auto"),
                        arm.index("scripts/verify_source_upgrade.py --binary target/release/oxid"))
        package = (workflows / "release.yml").read_text().split("\n  package:\n", 1)[1]
        step = ("        if: matrix.asset == 'oxid-linux-aarch64.tar.gz'\n"
                "        run: python -B scripts/verify_source_upgrade.py --archive dist/oxid-linux-aarch64.tar.gz\n")
        self.assertEqual(package.count(step), 1)
        self.assertLess(package.index("scripts/verify_release_install.py"), package.index(step))
        self.assertLess(package.index(step), package.index("uses: actions/attest-build-provenance@"))


class CompilerIdentityTests(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name)

    def test_both_archives_bind_installed_bytes_even_with_the_same_version(self):
        binary = self.root / "oxid"
        binary.write_bytes(b"compiler build A")
        expected = hashlib.sha256(binary.read_bytes()).hexdigest()
        tar = self.root / "unix.tar.gz"
        with tarfile.open(tar, "w:gz") as package:
            package.add(binary, arcname="oxid")
        zip_path = self.root / "windows.zip"
        with zipfile.ZipFile(zip_path, "w") as package:
            package.write(binary, "oxid.exe")
        for archive in (tar, zip_path):
            self.assertEqual(installer.archived_executable_digest(archive), expected)
        installer.check_installed_binary(binary, expected)
        binary.write_bytes(b"compiler build B")
        with self.assertRaisesRegex(ValueError, "differs"):
            installer.check_installed_binary(binary, expected)

    def test_localized_guides_have_the_same_programs_and_only_bundled_links(self):
        bundled = {path.name for path in package_release.OFFLINE_FILES if path.parent == Path("docs")}
        examples = []
        for guide in package_release.GUIDES:
            source = installer.ROOT / guide
            original = source.read_bytes()
            body = package_release.guide_bytes(source, "1.0.0-rc.12")
            self.assertEqual(body, original.replace(b"# Oxid ", b"# Oxid 1.0.0-rc.12 ", 1))
            text = body.decode("utf-8")
            snippets = re.findall(r"```(oxid|sh)\r?\n(.*?)\r?\n```", text, re.DOTALL)
            self.assertEqual([language for language, _ in snippets], ["oxid", "sh", "oxid", "sh"])
            examples.append(snippets)
            links = re.findall(r"\]\(([^)#]+)(?:#[^)]+)?\)", text)
            self.assertEqual(set(links), bundled - {guide.name})
        self.assertEqual(examples, [examples[0]] * 3)

    def test_unrecognized_guide_heading_cannot_be_packaged(self):
        path = self.root / "unknown.md"
        path.write_bytes(b"# Another program\n")
        with self.assertRaisesRegex(ValueError, "missing Oxid heading"):
            package_release.guide_bytes(path, "1.0.0")

    def test_offline_material_matches_the_candidate_before_installation(self):
        compiler = self.root / "binary"
        compiler.write_bytes(b"candidate")
        version = self.root / "VERSION"
        version.write_bytes(b"1.0.0-rc.2\n")
        guide = self.root / "modified"
        original = (installer.ROOT / "docs/OFFLINE.md").read_bytes()
        guide.write_bytes(b"!" + original[1:])
        sources = []
        for path in package_release.PACKAGE_FILES:
            source = installer.ROOT / path if path.parts[0] != ".oxid" else compiler
            if path in package_release.GUIDES:
                data = package_release.guide_bytes(source, "1.0.0-rc.2")
                self.assertTrue(data.startswith(b"# Oxid 1.0.0-rc.2 "))
                source = self.root / path.name
                source.write_bytes(data)
            sources.append((source, path.as_posix()))
        for name, binary, writer in (("oxid.zip", "oxid.exe", package_release.write_zip),
                                     ("oxid.tar.gz", "oxid", package_release.write_tar_gz)):
            archive = self.root / name
            files = [(compiler, binary), (version, "VERSION"), (compiler, "RUNTIME.json"), *sources]
            writer(archive, files)
            self.assertEqual(installer.check_offline_files(archive, "1.0.0-rc.2"), b"candidate")
            with self.assertRaisesRegex(ValueError, "differs"):
                installer.check_offline_files(archive, "1.0.0-rc.1")
            for case, members in (
                ("missing runtime", [row for row in files if row[1] != "RUNTIME.json"]),
                ("missing guide", [row for row in files if row[1] != "docs/START_ZH.md"]),
                ("wrong edition", [(installer.ROOT / key if key == "docs/START_JP.md" else path, key)
                                   for path, key in files]),
                ("missing", [row for row in files if row[1] != "install.sh"]),
                ("changed", [(guide if key == "docs/OFFLINE.md" else path, key) for path, key in files]),
                ("extra", files + [(compiler, "other")]),
            ):
                with self.subTest(archive=name, case=case):
                    writer(archive, members)
                    with self.assertRaises(ValueError):
                        installer.check_offline_files(archive, "1.0.0-rc.2")

    def test_tar_rejects_duplicate_missing_or_linked_compilers(self):
        archive = self.root / "unix.tar.gz"
        for types in ([], [tarfile.REGTYPE, tarfile.REGTYPE], [tarfile.SYMTYPE]):
            with self.subTest(types=types), tarfile.open(archive, "w:gz") as package:
                for kind in types:
                    member = tarfile.TarInfo("oxid")
                    member.type = kind
                    package.addfile(member, io.BytesIO())
            with self.assertRaisesRegex(ValueError, "regular root oxid"):
                installer.archived_executable_digest(archive)

    def test_zip_rejects_nested_or_linked_compilers(self):
        archive = self.root / "windows.zip"
        for name in ("nested/oxid.exe", "oxid.exe"):
            with self.subTest(name=name), zipfile.ZipFile(archive, "w") as package:
                item = zipfile.ZipInfo(name)
                item.external_attr = (stat.S_IFLNK if name == "oxid.exe" else stat.S_IFREG) << 16
                package.writestr(item, b"other")
            with self.assertRaisesRegex(ValueError, "root oxid.exe"):
                installer.archived_executable_digest(archive)


class PublishedUpgradeTests(unittest.TestCase):
    asset = "oxid-linux-x86_64.tar.gz"

    def test_same_version_and_newer_releases_are_never_baselines(self):
        for candidate, expected in (
            ("0.8.0", None),
            ("0.9.0-rc.1", "0.8.0"),
            ("0.9.0+local", "0.8.0"),
            ("0.10.0", "0.9.0"),
            ("1.0.0-rc.1", "0.9.0"),
        ):
            with self.subTest(candidate=candidate):
                self.assertEqual(installer.newest_published_previous(candidate, self.asset), expected)

    def test_archive_verification_receives_the_archive_and_published_baseline(self):
        archive = Path("dist") / self.asset
        previous = (Path("downloaded") / self.asset, "0.9.0")
        with (patch.object(installer, "host_asset", return_value=self.asset),
              patch.object(installer, "load_package_version", return_value="1.0.0-rc.1"),
              patch.object(installer, "fetch_previous", return_value=previous) as fetch,
              patch.object(installer, "verify") as verify):
            installer.verify_archive(archive, None, "auto")
        self.assertEqual(fetch.call_args.args[1:3], (self.asset, "0.9.0"))
        verify.assert_called_once_with(archive, previous)

    def test_inaugural_platform_checks_installation_without_fetching(self):
        asset = "oxid-linux-aarch64.tar.gz"
        archive = Path("dist") / asset
        with (patch.object(installer, "host_asset", return_value=asset),
              patch.object(installer, "load_package_version", return_value="1.0.0-rc.1"),
              patch.object(installer, "fetch_previous") as fetch,
              patch.object(installer, "verify") as verify,
              patch("sys.stdout")):
            installer.verify_archive(archive, None, "auto")
        fetch.assert_not_called()
        verify.assert_called_once_with(archive)


if __name__ == "__main__":
    unittest.main()
