#!/usr/bin/env python3
"""Exercise HTTPS catalog search, package restore and mirroring with a local TLS server."""
import argparse
from contextlib import contextmanager
import hashlib
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
import os
from pathlib import Path
import ssl
import subprocess
import tempfile
import threading


TOKEN = "test-token+only/for.the_fixture="
HEADER = b"Oxid registry catalog 1\n"


def require(condition, message):
    if not condition:
        raise ValueError(message)


def invoke(compiler, cwd, environment, args, status=0):
    result = subprocess.run([str(compiler), *args], cwd=cwd, env=environment,
                            capture_output=True, timeout=45)
    require(result.returncode == status,
            f"{args[:2]} exited {result.returncode}: {result.stderr[:256]!r}")
    require(TOKEN.encode() not in result.stdout + result.stderr, "registry disclosed its access token")
    return result


def export(compiler, root, environment):
    registry = root / "index"
    invoke(compiler, root, environment, ["registry", "init", str(registry)])
    source = registry.as_uri()
    require(invoke(compiler, root, environment, ["registry", "catalog", source]).stdout == HEADER,
            "empty catalog should contain only a header")
    for ordinal, (name, version) in enumerate((("math", "1.2.0"), ("bytes", "1.0.0"), ("math", "1.10.0"))):
        project = root / f"package-{ordinal}"
        (project / "src").mkdir(parents=True)
        (project / "oxid.toml").write_text(
            f'[project]\nname = "{name}"\nversion = "{version}"\n'
            'edition = "typed-preview"\nkind = "lib"\nentry = "src/lib.ox"\n'
        )
        (project / "src/lib.ox").write_text("pub fn value() -> i32 { return 42; }\n")
        invoke(compiler, project, environment, ["lock", "--offline"])
        invoke(compiler, project, environment, ["publish", "--registry", source])
    invoke(compiler, root, environment, ["registry", "yank", source, "math", "1.10.0"])
    body = invoke(compiler, root, environment, ["registry", "catalog", source]).stdout
    require(body == HEADER + b"bytes 1.0.0\nmath 1.2.0\n", "catalog exported a stale or yanked version")
    return body


def source_package(compiler, root, environment):
    project = root / "package-source"
    (project / "src").mkdir(parents=True)
    (project / "oxid.toml").write_text(
        '[project]\nname = "package-source"\nversion = "0.1.0"\n'
        'edition = "typed-preview"\nentry = "src/main.ox"\n'
        '[build]\nentry-mode = "result"\n'
    )
    (project / "src/main.ox").write_text("fn main() -> i32 { return 42; }\n")
    archive = root / "published.oxpkg.tar"
    invoke(compiler, project, environment, ["lock", "--offline"])
    invoke(compiler, project, environment, ["package", "--frozen", "--output", str(archive)])
    return archive.read_bytes()


def release_files(compiler, root, environment):
    registry = root / "index"
    library = root / "library"
    (library / "src").mkdir(parents=True)
    (library / "oxid.toml").write_text(
        '[project]\nname = "bridge"\nversion = "1.0.0"\n'
        'edition = "typed-preview"\nkind = "lib"\n'
        '[dependencies]\n'
        f'math = {{ registry = "{registry.as_uri()}", package = "math", version = "1.2.0" }}\n'
    )
    (library / "src/lib.ox").write_text(
        "use crate::math::value;\npub fn answer() -> i32 { return value(); }\n"
    )
    invoke(compiler, library, environment, ["lock"])
    invoke(compiler, library, environment, ["publish", "--registry", registry.as_uri()])
    return {
        f"/packages/{name}/{version}/{filename}": (registry / "packages" / name / version / filename).read_bytes()
        for name, version in (("math", "1.2.0"), ("bridge", "1.0.0"))
        for filename in ("release.toml", "artifact.tar")
    }


@contextmanager
def serve(root, catalog, package, releases):
    private_key = root / "key.pem"
    certificate = root / "cert.pem"
    subprocess.run([
        "openssl", "req", "-new", "-newkey", "rsa:2048", "-days", "1", "-x509", "-nodes",
        "-subj", "/CN=127.0.0.1", "-addext", "subjectAltName=IP:127.0.0.1",
        "-keyout", str(private_key), "-out", str(certificate),
    ], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, timeout=30, check=True)
    requests = []

    class Handler(BaseHTTPRequestHandler):
        def log_message(self, *_):
            pass

        def do_GET(self):
            authorization = self.headers.get("Authorization")
            requests.append((self.path, authorization))
            if self.path == "/public":
                self.respond(200, catalog)
            elif not authorization:
                self.respond(401)
            elif authorization != "Bearer " + TOKEN:
                self.respond(403)
            elif self.path == "/catalog":
                self.respond(200, catalog)
            elif self.path == "/package":
                self.respond(200, package)
            elif self.path in releases:
                self.respond(200, releases[self.path])
            elif self.path.startswith("/damaged/") and self.path.removeprefix("/damaged") in releases:
                data = releases[self.path.removeprefix("/damaged")]
                if self.path.endswith("artifact.tar"):
                    data = bytes([data[0] ^ 1]) + data[1:]
                self.respond(200, data)
            elif self.path.startswith("/wrong-length/") and self.path.removeprefix("/wrong-length") in releases:
                data = releases[self.path.removeprefix("/wrong-length")]
                if self.path.endswith("release.toml"):
                    body, count = data.rsplit(b"bytes = ", 1)
                    data = body + f"bytes = {int(count) + 1}\n".encode()
                self.respond(200, data)
            elif self.path == "/corrupt":
                self.respond(200, b"damaged source archive")
            elif self.path == "/oversized-package":
                self.send_response(200)
                self.send_header("Content-Length", str(64 * 1024 * 1024 + 1))
                self.end_headers()
            elif self.path == "/redirect":
                self.respond(302, extra=("Location", "/secret-target"))
            elif self.path == "/large":
                self.respond(200, b"x" * (1024 * 1024 + 1))
            elif self.path == "/many":
                packages = "".join(f"package-{number:04} 1.0.0\n" for number in range(4097))
                self.respond(200, HEADER + packages.encode())
            elif self.path == "/malformed":
                self.respond(200, HEADER + b"bytes 1.0.0\nbytes 2.0.0\n")
            else:
                self.respond(404)

        def respond(self, status, body=b"", extra=None):
            self.send_response(status)
            self.send_header("Content-Length", str(len(body)))
            if extra:
                self.send_header(*extra)
            self.end_headers()
            try:
                self.wfile.write(body)
            except (BrokenPipeError, ConnectionResetError):
                pass

    with ThreadingHTTPServer(("127.0.0.1", 0), Handler) as server:
        context = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
        context.load_cert_chain(certificate, private_key)
        server.socket = context.wrap_socket(server.socket, server_side=True)
        server_thread = threading.Thread(target=server.serve_forever)
        server_thread.start()
        try:
            yield f"https://127.0.0.1:{server.server_port}", certificate, requests
        finally:
            server.shutdown()
            server_thread.join()


def verify_source_download(compiler, root, base, body, authorized, requests):
    sha256 = hashlib.sha256(body).hexdigest()
    url = base + "/package"
    authorization = ["--token-env", "OXID_REGISTRY_TOKEN"]
    target = root / "extracted"
    result = invoke(compiler, root, authorized, [
        "package", "--verify", url, "--sha256", sha256, "--message-format=json",
        *authorization,
    ])
    summary = json.loads(result.stdout)
    require(summary["success"] and summary["archive"] == url and summary["sha256"] == sha256,
            "HTTPS verify returned the wrong package identity")
    result = invoke(compiler, root, authorized, [
        "package", "--extract", url, "--sha256", sha256, "--output", str(target),
        "--message-format=json", *authorization,
    ])
    summary = json.loads(result.stdout)
    require(summary["success"] and summary["output"] == str(target), "HTTPS extraction failed")
    result = invoke(compiler, target / summary["root"], authorized, ["run", "--frozen"])
    require(result.stdout == b"42\n", "the HTTPS package could not run offline")

    errors = root / "failed-extractions"
    errors.mkdir()
    bad = errors / "unpublished"
    missing = ["package", "--extract", url, "--output", str(bad), *authorization]
    before = len(requests)
    result = invoke(compiler, root, authorized, missing, status=1)
    require(b"require --sha256" in result.stderr and len(requests) == before,
            "an HTTPS request started before digest admission")
    result = invoke(compiler, root, authorized, [
        "package", "--extract", url, "--sha256", sha256, "--output", str(target), *authorization,
    ], status=1)
    require(b"already exists" in result.stderr and len(requests) == before,
            "an existing output triggered an HTTPS request")
    for route, digest, credentials, expected in (
        ("/package", "0" * 64, authorization, b"does not match the supplied SHA-256"),
        ("/corrupt", sha256, authorization, b"does not match the supplied SHA-256"),
        ("/corrupt", hashlib.sha256(b"damaged source archive").hexdigest(),
         authorization, b"invalid source package"),
        ("/package", sha256, [], b"authorization failed"),
        ("/oversized-package", sha256, authorization, b"exceeds 64 MiB"),
    ):
        result = invoke(compiler, root, authorized, [
            "package", "--extract", base + route, "--sha256", digest, "--output", str(bad),
            *credentials,
        ], status=1)
        require(expected in result.stderr and not any(errors.iterdir()),
                "failed HTTPS extraction left output or staging files")


def verify_registry_mirror(compiler, root, base, releases, authorized, requests):
    registry = root / "mirror"
    invoke(compiler, root, authorized, ["registry", "init", str(registry)])
    credentials = ["--token-env", "OXID_REGISTRY_TOKEN"]
    expected = {path: hashlib.sha256(data).hexdigest()
                for path, data in releases.items() if path.endswith("artifact.tar")}

    def mirror(name, version, origin=base, digest=None, token=credentials, status=0):
        sha256 = expected[f"/packages/{name}/{version}/artifact.tar"] if digest is None else digest
        return invoke(compiler, root, authorized, [
            "registry", "mirror", registry.as_uri(), name, version, origin, "--sha256", sha256, *token,
        ], status=status)

    failures = ((base, "0" * 64, credentials, b"does not match the supplied SHA-256", 1),
                (base, None, [], b"authorization failed", 1),
                (base + "/damaged", None, credentials, b"does not match its SHA-256/length", 2))
    for origin, digest, token, error, request_count in failures:
        before = len(requests)
        result = mirror("math", "1.2.0", origin, digest, token, status=1)
        require(error in result.stderr and len(requests) == before + request_count
                and not any((registry / "packages").iterdir()), "a failed mirror left files or fetched extra data")
    mirror("math", "1.2.0")
    mirror("bridge", "1.0.0")
    before = len(requests)
    result = mirror("math", "1.2.0", base + "/unreachable")
    require(result.stdout.startswith(b"already mirrored ") and len(requests) == before,
            "a retry downloaded an existing release")
    mirror("math", "1.2.0", digest="0" * 64, status=1)
    for path, data in releases.items():
        require((registry / path.lstrip("/")).read_bytes() == data, "mirroring changed release bytes")

    app = root / "mirror-client"
    (app / "src").mkdir(parents=True)
    (app / "oxid.toml").write_text(
        '[project]\nname = "mirror-client"\nedition = "typed-preview"\n'
        '[build]\nentry-mode = "result"\n[dependencies]\n'
        f'bridge = {{ registry = "{registry.as_uri()}", package = "bridge", version = "^1.0.0" }}\n'
    )
    (app / "src/main.ox").write_text("use crate::bridge::answer;\nfn main() -> i32 { return answer(); }\n")
    invoke(compiler, app, authorized, ["lock"])
    registry.rename(root / "moved-mirror")
    result = invoke(compiler, app, authorized, ["run", "--frozen"])
    require(result.stdout == b"42\n" and len(requests) == before,
            "the mirrored dependency graph could not run offline")

    lock = (app / "oxid.lock").read_bytes()
    cache = app / ".oxid/registry"
    record = releases["/packages/math/1.2.0/release.toml"]
    entry, = (folder for folder in cache.iterdir() if (folder / "release.toml").read_bytes() == record)
    source = entry / "source/src/lib.ox"
    original = source.read_bytes()
    damaged = b"pub fn value() -> i32 { return -1; }\n"
    source.write_bytes(damaged)
    repair = ["registry", "repair-cache", registry.as_uri(), "math", "1.2.0", "--from"]
    for origin, token, error, count in (
            (base, [], b"authorization failed", 1),
            (base + "/wrong-length", credentials, b"length differs from oxid.lock", 1),
            (base + "/damaged", credentials, b"does not match its SHA-256/length", 2)):
        before = len(requests)
        result = invoke(compiler, app, authorized, [*repair, origin, *token], status=1)
        require(error in result.stderr and len(requests) == before + count
                and source.read_bytes() == damaged and (app / "oxid.lock").read_bytes() == lock,
                "failed HTTPS repair changed the cache or lock")
        require(not list(app.glob(".oxid-registry-*")) and not list(cache.glob(".oxid-registry-*")),
                "failed HTTPS repair left temporary files")
    before = len(requests)
    invoke(compiler, app, authorized, [*repair, base, *credentials])
    require(source.read_bytes() == original and (app / "oxid.lock").read_bytes() == lock
            and len(requests) == before + 2, "HTTPS repair did not restore the locked source")
    require(invoke(compiler, app, authorized, ["run", "--frozen"]).stdout == b"42\n"
            and len(requests) == before + 2, "repaired project queried the registry during frozen execution")

    bridge_record = releases["/packages/bridge/1.0.0/release.toml"]
    bridge_entry, = (folder for folder in cache.iterdir()
                     if (folder / "release.toml").read_bytes() == bridge_record)
    saved_bridge = root / "saved-bridge-cache"
    bridge_entry.rename(saved_bridge)
    source.write_bytes(damaged)
    restore_locked = ["registry", "repair-cache", registry.as_uri(), "--all", "--from", base,
                      *credentials]
    before = len(requests)
    result = invoke(compiler, app, authorized, restore_locked)
    require(result.stdout == b"restored 2 cached releases from oxid.lock\n"
            and source.read_bytes() == original and (app / "oxid.lock").read_bytes() == lock,
            "bulk HTTPS repair did not restore the complete locked graph")
    require((bridge_entry / "artifact.tar").read_bytes() == (saved_bridge / "artifact.tar").read_bytes(),
            "bulk HTTPS repair changed the locked dependency artifact")
    expected = {f"/packages/{entry}/{item}" for entry in ("math/1.2.0", "bridge/1.0.0")
                for item in ("release.toml", "artifact.tar")}
    require(len(requests) == before + 4
            and set(requests[before:]) == {(path, "Bearer " + TOKEN) for path in expected},
            "bulk HTTPS repair requested unexpected releases")
    offline = {name: value for name, value in authorized.items() if name != "OXID_REGISTRY_TOKEN"}
    require(invoke(compiler, app, offline, ["run", "--frozen"]).stdout == b"42\n"
            and len(requests) == before + 4 and (app / "oxid.lock").read_bytes() == lock,
            "bulk-repaired project did not run offline with its original lock")
    unpinned = (root / "unpinned-registry").as_uri()
    result = invoke(compiler, app, authorized,
                    ["registry", "repair-cache", unpinned, "--all", "--from", base, *credentials],
                    status=1)
    require(b"no releases from this registry appear in oxid.lock" in result.stderr
            and len(requests) == before + 4, "bulk repair queried an unpinned registry")


def verify_https_dependencies(compiler, root, base, releases, authorized, requests):
    client = root / "direct-client"
    (client / "src").mkdir(parents=True)
    (client / "src/main.ox").write_text(
        "use crate::bridge::answer;\nfn main() -> i32 { return answer(); }\n"
    )
    manifest = client / "oxid.toml"
    cache = client / ".oxid/registry"
    lock = client / "oxid.lock"
    credentials = ["--token-env", "OXID_REGISTRY_TOKEN"]
    versions = {"math": "1.2.0", "bridge": "1.0.0"}
    digests = {name: hashlib.sha256(releases[f"/packages/{name}/{version}/artifact.tar"]).hexdigest()
               for name, version in versions.items()}
    project = (
        '[project]\nname = "direct-client"\nversion = "0.1.0"\nedition = "typed-preview"\n'
        '[build]\nentry-mode = "result"\n[dependencies]\n'
        f'bridge = {{ registry = "{base}", package = "bridge", version = "1.0.0", '
        f'sha256 = "{digests["bridge"]}" }}\n'
    )
    manifest.write_text(project)

    def fetch(name, digest=None, token=credentials, origin=base, status=0):
        return invoke(compiler, client, authorized, [
            "registry", "fetch", origin, name, versions[name], "--sha256", digest or digests[name], *token,
        ], status=status)

    start = len(requests)
    result = invoke(compiler, client, authorized, ["lock"], status=1)
    require(b"oxid registry fetch" in result.stderr and not lock.exists(),
            "a missing dependency did not request explicit admission")
    fetch("math", origin=base + "/../packages", status=1)
    fetch("math", digest="ABC", status=1)
    require(len(requests) == start, "an invalid origin, digest or manifest initiated a download")
    for tokens, digest, error in (([], None, b"authorization failed"),
                                  (credentials, "0" * 64, b"does not match the supplied SHA-256")):
        result = fetch("math", digest=digest, token=tokens, status=1)
        require(error in result.stderr and not any(cache.iterdir()), "failed fetch left cache entries")
    fetch("bridge")
    start = len(requests)
    result = invoke(compiler, client, authorized, ["lock"], status=1)
    require(b"math 1.2.0" in result.stderr and len(requests) == start and not lock.exists(),
            "a transitive release was not independently admitted")
    fetch("math")
    start = len(requests)
    require(fetch("bridge", token=[]).stdout.startswith(b"already cached "), "cache hit failed")
    for mismatch in (
        project.replace(digests["bridge"], "0" * 64),
        project + f'z = {{ registry="{base}", package="math", version="1.2.0", sha256="{"0" * 64}" }}\n',
    ):
        manifest.write_text(mismatch)
        result = invoke(compiler, client, authorized, ["lock"], status=1)
        require(b"manifest SHA-256" in result.stderr and not lock.exists(),
                "a conflicting manifest pin reached the lock")
    manifest.write_text(project)
    invoke(compiler, client, authorized, ["lock"])
    expected_lock = lock.read_bytes()
    require(base.encode() in expected_lock and all(h.encode() in expected_lock for h in digests.values())
            and TOKEN.encode() not in expected_lock, "lock did not preserve the trusted identities")
    result = fetch("math", digest="0" * 64, status=1)
    require(b"conflicts with oxid.lock" in result.stderr, "fetch accepted a conflicting locked digest")
    require(invoke(compiler, client, authorized, ["run", "--frozen"]).stdout == b"42\n",
            "the locked HTTPS client produced the wrong result")
    cache.rename(root / "original-cache")
    for mode in ("--locked", "--offline", "--frozen"):
        result = invoke(compiler, client, authorized, ["run", mode], status=1)
        require(b"not cached" in result.stderr, "an absent cache was not diagnosed")
    repair = ["registry", "repair-cache", base, "--all"]
    invoke(compiler, client, authorized, [*repair, "--from", base, *credentials], status=1)
    require(len(requests) == start and lock.read_bytes() == expected_lock,
            "an offline command changed the lock or contacted the registry")
    result = invoke(compiler, client, authorized, [*repair, *credentials])
    require(result.stdout == b"restored 2 cached releases from oxid.lock\n"
            and len(requests) == start + 4 and lock.read_bytes() == expected_lock,
            "direct cache restoration failed")
    return client


def verify_disconnected(compiler, root, client, environment):
    require(invoke(compiler, client, environment, ["run", "--frozen"]).stdout == b"42\n",
            "the direct client failed after server shutdown")
    archive = root / "direct.oxpkg.tar"
    invoke(compiler, client, environment, ["package", "--frozen", "--output", str(archive)])
    require(TOKEN.encode() not in archive.read_bytes(), "credentials were bundled in the source package")
    output = root / "direct-extracted"
    result = invoke(compiler, client, environment, [
        "package", "--extract", str(archive), "--output", str(output),
        "--sha256", hashlib.sha256(archive.read_bytes()).hexdigest(), "--message-format=json",
    ])
    restored = output / json.loads(result.stdout)["root"]
    require(invoke(compiler, restored, environment, ["run", "--frozen"]).stdout == b"42\n",
            "a restored package depended on the original registry")


def verify(compiler, root):
    environment = dict(os.environ, NO_PROXY="127.0.0.1", no_proxy="127.0.0.1")
    for key in ("CURL_CA_BUNDLE", "SSL_CERT_FILE", "SSL_CERT_DIR", "OXID_REGISTRY_TOKEN"):
        environment.pop(key, None)
    settings = root / "curl-config"
    settings.mkdir()
    (settings / ".curlrc").write_text("location\n")
    environment["CURL_HOME"] = str(settings)
    catalog = export(compiler, root, environment)
    package = source_package(compiler, root, environment)
    releases = release_files(compiler, root, environment)
    with serve(root, catalog, package, releases) as (base, certificate, requests):
        trusted = dict(environment, CURL_CA_BUNDLE=str(certificate))
        authorized = dict(trusted, OXID_REGISTRY_TOKEN=TOKEN)

        def search(path, env=authorized, prefix=None, status=0, token_env="OXID_REGISTRY_TOKEN"):
            args = ["registry", "search", base + path]
            if prefix:
                args.append(prefix)
            if token_env:
                args.extend(["--token-env", token_env])
            return invoke(compiler, root, env, args, status=status)

        require(search("/catalog").stdout == b"bytes 1.0.0\nmath 1.2.0\n", "complete search failed")
        require(search("/catalog", prefix="ma").stdout == b"math 1.2.0\n", "prefix search failed")
        require(search("/catalog", prefix="nomatch").stdout == b"No packages match.\n", "empty search failed")
        public = search("/public", authorized, token_env=None)
        require(public.stdout == b"bytes 1.0.0\nmath 1.2.0\n" and requests[-1] == ("/public", None),
                "public search sent an inherited token")
        result = search("/catalog", authorized, status=1, token_env=None)
        require(b"authorization failed" in result.stderr and requests[-1] == ("/catalog", None),
                "curl received a token without an explicit option")
        result = search("/catalog", dict(trusted, OXID_REGISTRY_TOKEN="wrong-token"), status=1)
        require(b"authorization failed" in result.stderr and not result.stdout, "missing authentication error")
        before = len(requests)
        result = search("/catalog", trusted, status=1)
        require(b"variable is unset" in result.stderr and len(requests) == before, "unset token reached the registry")
        result = search("/catalog", authorized, status=1, token_env="invalid=variable")
        require(b"variable name" in result.stderr and len(requests) == before, "invalid variable reached the registry")
        result = search("/catalog", dict(environment, OXID_REGISTRY_TOKEN=TOKEN), status=1)
        require(b"certificate" in result.stderr and len(requests) == before, "untrusted TLS reached the registry")
        result = search("/catalog", dict(trusted, OXID_REGISTRY_TOKEN="bad\nheader"), status=1)
        require(b"valid bearer token" in result.stderr and len(requests) == before, "invalid token reached the registry")
        result = search("/redirect", status=1)
        require(b"HTTP 302" in result.stderr and len(requests) == before + 1, "redirect was followed")
        require(b"exceeds 1 MiB" in search("/large", status=1).stderr, "oversized catalog was accepted")
        require(b"4096-package limit" in search("/many", prefix="math", status=1).stderr,
                "search skipped validation of nonmatching packages")
        require(b"unique and sorted" in search("/malformed", status=1).stderr, "duplicate names were accepted")
        require(requests[0] == ("/catalog", "Bearer " + TOKEN), "request did not authenticate")
        verify_source_download(compiler, root, base, package, authorized, requests)
        verify_registry_mirror(compiler, root, base, releases, authorized, requests)
        client = verify_https_dependencies(compiler, root, base, releases, authorized, requests)
    verify_disconnected(compiler, root, client, environment)
    print("HTTPS search, source packages, registry mirroring, pinned dependencies and cache repair passed")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("compiler", type=Path)
    args = parser.parse_args()
    with tempfile.TemporaryDirectory(prefix="oxid-registry-https-") as directory:
        verify(args.compiler.resolve(strict=True), Path(directory))


if __name__ == "__main__":
    main()
