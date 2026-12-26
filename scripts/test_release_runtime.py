"""Check runtime manifests using small executable headers for each target."""
import hashlib
import json
from pathlib import Path
import struct
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch

import package_release
import release_runtime as runtime
import verify_release_install as install
import verify_release_provenance as provenance


def elf(machine):
    return b"\x7fELF\x02\x01\x01" + bytes(9) + struct.pack("<HH", 3, machine)


def macho(cpu, platform=1):
    build = struct.pack("<6I", 0x32, 24, platform, 0x000b0102, 0, 0)
    dylib = struct.pack("<6I", 12, 56, 24, 0, 0, 0) + b"/usr/lib/libSystem.B.dylib".ljust(32, b"\0")
    return struct.pack("<8I", 0xfeedfacf, cpu, 0, 2, 2, 80, 0, 0) + build + dylib


def pe():
    data = bytearray(1024)
    data[:2] = b"MZ"
    struct.pack_into("<I", data, 60, 64)
    struct.pack_into("<4sHHIIIHH", data, 64, b"PE\0\0", 0x8664, 1, 0, 0, 0, 240, 2)
    struct.pack_into("<H", data, 88, 0x20b)
    struct.pack_into("<I", data, 88 + 108, 16)
    struct.pack_into("<II", data, 88 + 120, 4096, 40)
    struct.pack_into("<II", data, 88 + 216, 4160, 64)
    struct.pack_into("<III", data, 88 + 240 + 12, 4096, 512, 512)
    struct.pack_into("<I", data, 512 + 12, 4352)
    struct.pack_into("<II", data, 576, 1, 4384)
    data[768:781] = b"KERNEL32.dll\0"
    data[800:811] = b"USER32.dll\0"
    return bytes(data)


class RuntimeManifestTests(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.binary = Path(tmp.name) / "oxid"

    def test_signed_assets_cover_all_inspected_platforms(self):
        self.assertEqual(set(runtime.TARGETS), provenance.ASSETS)

    def test_glibc_versions_are_numeric_and_weak_references_are_optional(self):
        for machine, arch in [(62, "x86_64"), (183, "aarch64")]:
            self.binary.write_bytes(elf(machine))
            out = (b"[Requesting program interpreter: /lib/ld.so]\n"
                   b"(NEEDED) Shared library: [libc.so.6]\n"
                   b"Name: GLIBC_2.9  Flags: none  Version: 3\n"
                   b"Name: GLIBC_2.34  Flags: none  Version: 14\n"
                   b"Name: GLIBC_2.39  Flags: WEAK  Version: 15\n")
            with patch.object(subprocess, "run", return_value=subprocess.CompletedProcess([], 0, out, b"")):
                manifest = runtime.runtime_manifest(self.binary, f"oxid-linux-{arch}.tar.gz")
            info = json.loads(manifest)
            self.assertEqual(info["architecture"], arch)
            self.assertEqual(info["libraries"], ["libc.so.6"])
            self.assertEqual(info["loader"], "/lib/ld.so")
            self.assertEqual(info["highest_required_glibc_symbol_version"], "2.34")

    def test_linux_rejects_wrong_architecture_or_incomplete_report(self):
        self.binary.write_bytes(elf(62))
        with patch.object(subprocess, "run", return_value=subprocess.CompletedProcess([], 0, b"", b"")) as inspect:
            with self.assertRaises(ValueError):
                runtime.runtime_manifest(self.binary, "oxid-linux-aarch64.tar.gz")
            inspect.assert_not_called()
            with self.assertRaises(ValueError):
                runtime.runtime_manifest(self.binary, "oxid-linux-x86_64.tar.gz")

    def test_macos_target_and_linked_system_library(self):
        for cpu, arch in [(0x01000007, "x86_64"), (0x0100000c, "aarch64")]:
            self.binary.write_bytes(macho(cpu))
            info = json.loads(runtime.runtime_manifest(self.binary, f"oxid-macos-{arch}.tar.gz"))
            self.assertEqual(info["minimum_macos"], "11.1.2")
            self.assertEqual(info["libraries"], ["/usr/lib/libSystem.B.dylib"])

    def test_macos_rejects_ios_wrong_cpu_and_truncated_load_command(self):
        for data in (macho(0x01000007, 2), macho(0x0100000c), macho(0x01000007)[:-1]):
            self.binary.write_bytes(data)
            with self.assertRaises(ValueError):
                runtime.runtime_manifest(self.binary, "oxid-macos-x86_64.tar.gz")

    def test_windows_imports_include_delay_loads(self):
        self.binary.write_bytes(pe())
        info = json.loads(runtime.runtime_manifest(self.binary, "oxid-windows-x86_64.zip"))
        self.assertEqual(info["libraries"], ["KERNEL32.dll", "USER32.dll"])
        self.assertEqual(info["executable_sha256"], hashlib.sha256(pe()).hexdigest())

    def test_windows_rejects_wrong_machine_bad_address_and_truncated_imports(self):
        for position in (68, 512 + 12, 576 + 4, 88 + 124):
            data = bytearray(pe())
            struct.pack_into("<I", data, position, 0xffffffff)
            self.binary.write_bytes(data)
            with self.assertRaises(ValueError):
                runtime.runtime_manifest(self.binary, "oxid-windows-x86_64.zip")

    def test_official_archives_are_reproducible_and_bind_the_staged_executable(self):
        work = self.binary.parent
        (work / "Cargo.toml").write_text('[package]\nversion="1.2.3"\n')
        for path in package_release.PACKAGE_FILES:
            target = work / path
            target.parent.mkdir(parents=True, exist_ok=True)
            target.write_bytes(b"bootstrap" if path.parts[0] == ".oxid" else (install.ROOT / path).read_bytes())
        for asset, source, data in [
            ("oxid-macos-x86_64.tar.gz", "oxid", macho(0x01000007)),
            ("oxid-macos-aarch64.tar.gz", "oxid", macho(0x0100000c)),
            ("oxid-windows-x86_64.zip", "oxid.exe", pe()),
        ]:
            with self.subTest(asset=asset):
                binary = work / source
                binary.write_bytes(data)
                archive = work / "dist" / asset
                command = [sys.executable, "-B", package_release.__file__, binary, asset]
                subprocess.run(command, cwd=work, capture_output=True, check=True, timeout=30)
                original = archive.read_bytes()
                manifest = install.check_offline_files(archive, "1.2.3")
                self.assertEqual(manifest, runtime.runtime_manifest(binary, asset))
                self.assertEqual(install.archived_executable_digest(archive), json.loads(manifest)["executable_sha256"])
                subprocess.run(command, cwd=work, capture_output=True, check=True, timeout=30)
                self.assertEqual(original, archive.read_bytes())

    def test_runtime_info_must_match_installed_bytes_and_target(self):
        self.binary.write_bytes(pe())
        asset = "oxid-windows-x86_64.zip"
        manifest = runtime.runtime_manifest(self.binary, asset)
        with patch.object(install, "host_asset", return_value=asset):
            install.check_runtime(self.binary, asset, manifest)
            with self.assertRaisesRegex(ValueError, "host"):
                install.check_runtime(self.binary, "oxid-macos-x86_64.tar.gz", manifest)
            with self.assertRaisesRegex(ValueError, "differs"):
                install.check_runtime(self.binary, asset, manifest.replace(b"USER32", b"FAKE32"))
            self.binary.write_bytes(pe() + b"different build")
            with self.assertRaisesRegex(ValueError, "differs"):
                install.check_runtime(self.binary, asset, manifest)
