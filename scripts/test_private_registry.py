"""Request and storage checks for the private registry WSGI application."""
import io
import os
from pathlib import Path
import sys
import tempfile
import unittest
from unittest.mock import patch

from private_registry import MAX_ARCHIVE, Registry


class PrivateRegistryTests(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name).resolve()
        (self.root / "registry.toml").touch()
        (self.root / "packages").mkdir()
        self.reader, self.writer = "a" * 32, "b" * 32
        self.app = Registry(sys.executable, self.root, self.reader, self.writer)
        self.path = "/packages/math/1.0.0/artifact.tar"

    def request(self, **changes):
        env = {
            "wsgi.url_scheme": "https", "wsgi.input": io.BytesIO(b"test"),
            "HTTP_AUTHORIZATION": "Bearer " + self.writer, "REQUEST_METHOD": "PUT",
            "HTTP_IF_NONE_MATCH": "*", "CONTENT_LENGTH": "4", "CONTENT_TYPE": "application/x-tar",
            "HTTP_X_OXID_SHA256": "a" * 64, "PATH_INFO": self.path,
        }
        status = []
        def start_response(code, headers):
            status.append(int(code.split()[0]))

        body = b"".join(self.app({**env, **changes}, start_response))
        self.assertEqual(len(status), 1)
        return status[0], body

    def test_tls_distinct_credentials_and_permissions(self):
        for pair in [(self.reader, self.reader), ("", self.writer), (self.reader, "x\n" * 32)]:
            with self.assertRaises(ValueError):
                Registry(sys.executable, self.root, *pair)
        self.assertEqual(self.request(**{"wsgi.url_scheme": "http"})[0], 403)
        self.assertEqual(self.request(HTTP_AUTHORIZATION="")[0], 401)
        self.assertEqual(self.request(HTTP_AUTHORIZATION="Bearer " + self.reader)[0], 403)

    def test_only_authenticated_readers_can_list_versions_of_a_valid_package(self):
        with patch.object(self.app, "oxid") as command:
            route = "/versions/math.txt"
            self.assertEqual(self.request(REQUEST_METHOD="GET", PATH_INFO=route, HTTP_AUTHORIZATION="")[0], 401)
            self.assertEqual(self.request(PATH_INFO=route)[0], 404)
            for path in ("/versions/../math.txt", "/versions/Math.txt", "/versions/math.json"):
                self.assertEqual(self.request(REQUEST_METHOD="GET", PATH_INFO=path)[0], 404)
            command.assert_not_called()
            command.return_value.returncode = 0
            command.return_value.stdout = b"Oxid registry versions 1\n1.2.0\n"
            self.assertEqual(self.request(REQUEST_METHOD="GET", PATH_INFO=route,
                                          HTTP_AUTHORIZATION="Bearer " + self.reader),
                             (200, command.return_value.stdout))
            command.assert_called_once_with("versions", self.root.as_uri(), "math")
            command.return_value.returncode = 1
            self.assertEqual(self.request(REQUEST_METHOD="GET", PATH_INFO=route), (404, b""))

    def test_invalid_uploads_do_not_invoke_import(self):
        with patch.object(self.app, "oxid") as command:
            for changes, status in [
                (dict(PATH_INFO="/packages/math/1.0.0/release.toml"), 405),
                (dict(PATH_INFO="/packages/math/4294967296.0.0/artifact.tar"), 404),
                (dict(PATH_INFO="/packages/math/01.0.0/artifact.tar"), 404),
                (dict(HTTP_IF_NONE_MATCH=""), 428),
                (dict(HTTP_X_OXID_SHA256="F" * 64), 400),
                (dict(CONTENT_TYPE="text/plain"), 400),
                (dict(CONTENT_LENGTH=""), 411),
                (dict(CONTENT_LENGTH=str(MAX_ARCHIVE + 1)), 413),
                (dict(CONTENT_LENGTH="5"), 400),
            ]:
                with self.subTest(changes=changes):
                    self.assertEqual(self.request(**changes)[0], status)
            command.assert_not_called()

    def test_one_version_is_immutable(self):
        target = self.root / self.path[1:]
        target.parent.mkdir(parents=True)
        target.write_bytes(b"published")
        self.assertEqual(self.request()[0], 412)
        self.assertEqual(self.request(REQUEST_METHOD="GET", HTTP_AUTHORIZATION="Bearer " + self.reader),
                         (200, b"published"))

    @unittest.skipIf(os.name == "nt", "requires POSIX link semantics")
    def test_linked_files_are_not_served(self):
        target = self.root / self.path[1:]
        target.parent.mkdir(parents=True)
        for create in (os.symlink, os.link):
            create(self.root / "registry.toml", target)
            self.assertEqual(self.request(REQUEST_METHOD="GET")[0], 404)
            target.unlink()

    def test_import_receives_no_credentials_and_cleans_up_on_failure(self):
        with patch("private_registry.subprocess.run") as run:
            run.return_value.returncode = 1
            self.assertEqual(self.request(), (422, b""))
            args, options = run.call_args
            self.assertEqual(options["env"], {"LANG": "C"})
            self.assertFalse(Path(args[0][-3]).exists())
            self.assertNotIn(self.writer, str(args))
            self.assertNotIn(self.reader, str(args[0][:-1]))


if __name__ == "__main__":
    unittest.main()
