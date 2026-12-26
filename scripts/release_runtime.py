"""Describe direct runtime dependencies without executing a release binary."""
from __future__ import annotations

import hashlib
import json
import os
from pathlib import Path
import re
import struct
import subprocess

TARGETS = {
    "oxid-linux-x86_64.tar.gz": ("linux", "x86_64"),
    "oxid-linux-aarch64.tar.gz": ("linux", "aarch64"),
    "oxid-macos-x86_64.tar.gz": ("macos", "x86_64"),
    "oxid-macos-aarch64.tar.gz": ("macos", "aarch64"),
    "oxid-windows-x86_64.zip": ("windows", "x86_64"),
}


def linux_dependencies(binary: Path, data: bytes, arch: str) -> dict:
    machine = {"x86_64": 62, "aarch64": 183}[arch]
    if (data[:7] != b"\x7fELF\x02\x01\x01" or int.from_bytes(data[18:20], "little") != machine
            or int.from_bytes(data[16:18], "little") not in (2, 3)):
        raise ValueError("expected a matching 64-bit Linux executable")
    result = subprocess.run(["readelf", "-W", "-l", "-d", "-V", str(binary.resolve())],
                            capture_output=True, timeout=30, env=dict(os.environ, LC_ALL="C"))
    if result.returncode or result.stderr:
        raise ValueError("cannot inspect Linux runtime dependencies with readelf")
    text = result.stdout.decode("ascii")
    loader = re.findall(r"Requesting program interpreter: ([^\]\n]+)\]", text)
    libraries = re.findall(r"\(NEEDED\).*?\[([^\]\n]+)\]", text)
    versions = re.findall(r"Name: GLIBC_([0-9.]+)\s+Flags: none\s", text)
    if len(loader) != 1 or not versions or "libc.so.6" not in libraries:
        raise ValueError("incomplete dynamic GNU/Linux runtime information")
    # Weak version references need not be implemented by the host.
    return {"loader": loader[0], "libraries": sorted(set(libraries)),
            "highest_required_glibc_symbol_version": max(versions, key=lambda v: tuple(map(int, v.split("."))))}


def macos_dependencies(data: bytes, arch: str) -> dict:
    # A thin 64-bit Mach-O executable followed by its load commands.
    cpu = {"x86_64": 0x01000007, "aarch64": 0x0100000c}[arch]
    magic, actual, _, kind, count, size = struct.unpack_from("<6I", data)
    if (magic, actual, kind) != (0xfeedfacf, cpu, 2) or 32 + size > len(data):
        raise ValueError("expected a matching 64-bit macOS executable")
    position = 32
    libraries = []
    minimum = None
    for _ in range(count):
        cmd, extent = struct.unpack_from("<II", data, position)
        end = position + extent
        if extent < 8 or end > 32 + size:
            raise ValueError("invalid Mach-O load command size")
        if cmd in (0xc, 0x80000018, 0x8000001f, 0x80000023):
            start, = struct.unpack_from("<I", data, position + 8)
            if start < 24 or start >= extent:
                raise ValueError("invalid Mach-O dependency name")
            name = position + start
            libraries.append(data[name:data.index(b"\0", name, end)].decode("utf-8"))
        elif cmd == 0x32:  # LC_BUILD_VERSION
            platform, minimum = struct.unpack_from("<II", data, position + 8)
            if extent < 24 or platform != 1:
                raise ValueError("expected a macOS deployment target")
        elif cmd == 0x24 and extent >= 16:  # LC_VERSION_MIN_MACOSX
            minimum, = struct.unpack_from("<I", data, position + 8)
        position = end
    if position != 32 + size or not minimum or not libraries:
        raise ValueError("incomplete macOS runtime information")
    return {"minimum_macos": f"{minimum >> 16}.{minimum >> 8 & 255}.{minimum & 255}",
            "libraries": sorted(set(libraries))}


def windows_dependencies(data: bytes) -> dict:
    pe, = struct.unpack_from("<I", data, 60)
    signature, machine, count, _, _, _, size, flags = struct.unpack_from("<4sHHIIIHH", data, pe)
    optional = pe + 24
    if (data[:2] != b"MZ" or signature != b"PE\0\0" or machine != 0x8664
            or flags & 0x2002 != 2 or size < 128 or data[optional:optional+2] != b"\x0b\x02"):
        raise ValueError("expected an x64 Windows executable")
    # Convert a PE relative virtual address to a range of bytes backed by a section.
    sections = [struct.unpack_from("<III", data, optional + size + i * 40 + 12) for i in range(count)]

    def locate(address):
        for base, length, raw in sections:
            if base <= address < base + length and raw + length <= len(data):
                return raw + address - base, raw + length
        raise ValueError("invalid PE import address")

    directory_count, = struct.unpack_from("<I", data, optional + 108)
    if not 2 <= directory_count <= (size - 112) // 8:
        raise ValueError("invalid PE directory count")
    libraries = []
    # Ordinary imports and optional delay-load imports use distinct descriptors.
    for index, stride, field in ((1, 20, 12), (13, 32, 4)):
        if index >= directory_count:
            continue
        address, length = struct.unpack_from("<II", data, optional + 112 + index * 8)
        if not address and not length:
            continue
        start, end = locate(address)
        if start + length > end:
            raise ValueError("invalid PE import directory length")
        for offset in range(start, start + length - stride + 1, stride):
            if not any(data[offset:offset+stride]):
                break
            if index == 13 and data[offset:offset+4] != b"\x01\x00\x00\x00":
                raise ValueError("unsupported PE delay-load descriptor")
            name, = struct.unpack_from("<I", data, offset + field)
            first, limit = locate(name)
            libraries.append(data[first:data.index(b"\0", first, limit)].decode("ascii"))
        else:
            raise ValueError("unterminated PE import directory")
    if not libraries:
        raise ValueError("missing Windows imports")
    return {"libraries": sorted(set(libraries))}


def runtime_manifest(binary: Path, asset: str) -> bytes:
    system, arch = TARGETS[asset]
    data = binary.read_bytes()
    try:
        if system == "linux":
            runtime = linux_dependencies(binary, data, arch)
        elif system == "macos":
            runtime = macos_dependencies(data, arch)
        else:
            runtime = windows_dependencies(data)
    except (struct.error, subprocess.TimeoutExpired) as error:
        raise ValueError(f"cannot read executable metadata for {asset}") from error
    if any(not name or not name.isprintable() for name in runtime["libraries"]):
        raise ValueError("invalid runtime library name")
    report = {"schema_version": 1, "os": system, "architecture": arch,
              "executable_sha256": hashlib.sha256(data).hexdigest(), **runtime}
    return (json.dumps(report, indent=2, sort_keys=True) + "\n").encode("ascii")
