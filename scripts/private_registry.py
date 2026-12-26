"""HTTPS-only WSGI endpoint for a private Oxid file registry."""
import hmac
import os
from pathlib import Path
import re
import stat
import subprocess
import tempfile


MAX_ARCHIVE = 64 * 1024 * 1024
PACKAGE = re.compile(
    r"/packages/([a-z][a-z0-9_-]{0,63})/"
    r"((?:0|[1-9][0-9]{0,9})(?:\.(?:0|[1-9][0-9]{0,9})){2})/"
    r"(release\.toml|artifact\.tar)"
)


def chunks(stream):
    with stream:
        while data := stream.read(65536):
            yield data


class Registry:
    def __init__(self, compiler, root, reader, publisher):
        self.compiler = Path(compiler).resolve(strict=True)
        self.root = Path(root).resolve(strict=True)
        if not (self.root / "registry.toml").is_file() or not (self.root / "packages").is_dir():
            raise ValueError("Initialize the registry with oxid registry init")
        if reader == publisher or not all(
            32 <= len(token) <= 4096 and re.fullmatch(r"[a-zA-Z0-9._~+/-]+=*", token)
            for token in (reader, publisher)
        ):
            raise ValueError("Provide separate read and publish bearer tokens of 32 to 4096 characters")
        self.reader = b"Bearer " + reader.encode("ascii")
        self.publisher = b"Bearer " + publisher.encode("ascii")

    def oxid(self, *args):
        return subprocess.run(
            [str(self.compiler), "registry", *args], stdin=subprocess.DEVNULL,
            capture_output=True, timeout=180, cwd=self.root, env={"LANG": "C"},
        )

    def __call__(self, environ, start_response):
        def respond(status, body=b""):
            start_response(status, [("Content-Type", "text/plain"), ("Content-Length", str(len(body))),
                                    ("Cache-Control", "private, no-store")])
            return [body]

        if environ.get("wsgi.url_scheme") != "https":
            return respond("403 Forbidden")
        auth = environ.get("HTTP_AUTHORIZATION", "").encode("latin-1")
        publish = hmac.compare_digest(auth, self.publisher)
        if not (hmac.compare_digest(auth, self.reader) or publish):
            return respond("401 Unauthorized")
        method = environ["REQUEST_METHOD"]
        path = environ["PATH_INFO"]
        try:
            if method == "GET" and path == "/packages.txt":
                catalog = self.oxid("catalog", self.root.as_uri())
                if catalog.returncode:
                    return respond("503 Service Unavailable")
                return respond("200 OK", catalog.stdout)
            versions = re.fullmatch(r"/versions/([a-z][a-z0-9_-]{0,63})\.txt", path)
            if method == "GET" and versions:
                result = self.oxid("versions", self.root.as_uri(), versions[1])
                if result.returncode:
                    return respond("404 Not Found")
                return respond("200 OK", result.stdout)
            match = PACKAGE.fullmatch(path)
            if not match or any(int(part) > 4294967295 for part in match[2].split(".")):
                return respond("404 Not Found")
            name, version, filename = match.groups()
            target = self.root / path[1:]
            if target.resolve() != target:
                return respond("404 Not Found")
            if method == "GET":
                if not target.is_file():
                    return respond("404 Not Found")
                stream = target.open("rb")
                metadata = os.fstat(stream.fileno())
                limit = MAX_ARCHIVE if filename == "artifact.tar" else 8192
                if not stat.S_ISREG(metadata.st_mode) or metadata.st_nlink != 1 or metadata.st_size > limit:
                    stream.close()
                    return respond("404 Not Found")
                start_response("200 OK", [
                    ("Content-Type", "application/octet-stream"),
                    ("Content-Length", str(metadata.st_size)), ("Cache-Control", "private, no-store"),
                ])
                return chunks(stream)
            if method != "PUT" or filename != "artifact.tar":
                return respond("405 Method Not Allowed")
            if not publish:
                return respond("403 Forbidden")
            if environ.get("HTTP_IF_NONE_MATCH") != "*":
                return respond("428 Precondition Required")
            digest = environ.get("HTTP_X_OXID_SHA256", "")
            if not re.fullmatch(r"[0-9a-f]{64}", digest) or environ.get("CONTENT_TYPE") != "application/x-tar":
                return respond("400 Bad Request")
            length = environ.get("CONTENT_LENGTH", "")
            if not re.fullmatch(r"[1-9][0-9]{0,9}", length):
                return respond("411 Length Required")
            remaining = int(length)
            if remaining > MAX_ARCHIVE:
                return respond("413 Content Too Large")
            if target.parent.exists():
                return respond("412 Precondition Failed")
            with tempfile.TemporaryDirectory(prefix="oxid-upload-") as directory:
                archive = Path(directory) / "artifact.tar"
                with archive.open("xb") as output:
                    while remaining:
                        block = environ["wsgi.input"].read(min(remaining, 65536))
                        if not block:
                            return respond("400 Bad Request")
                        output.write(block)
                        remaining -= len(block)
                result = self.oxid("import", self.root.as_uri(), name, version, str(archive), "--sha256", digest)
                if result.returncode:
                    if target.parent.exists():
                        return respond("412 Precondition Failed")
                    return respond("422 Unprocessable Content")
            return respond("201 Created")
        except (OSError, RuntimeError, subprocess.TimeoutExpired):
            return respond("503 Service Unavailable")


def create_app():
    """Load settings in the WSGI worker. Only the worker needs access to the tokens."""
    return Registry(os.environ["OXID_COMPILER"], os.environ["OXID_REGISTRY_ROOT"],
                    os.environ["OXID_READ_TOKEN"], os.environ["OXID_PUBLISH_TOKEN"])
