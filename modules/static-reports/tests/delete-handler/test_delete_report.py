import http.client
import os
import socket
import subprocess
import sys
import tempfile
import time
import unittest

HANDLER = os.path.join(os.path.dirname(__file__), "..", "..", "delete-report.py")


def free_port() -> int:
    with socket.socket() as s:
        s.bind(("127.0.0.1", 0))
        return s.getsockname()[1]


class DeleteReportTest(unittest.TestCase):
    def setUp(self) -> None:
        self.tmp = tempfile.TemporaryDirectory()
        self.root = os.path.join(self.tmp.name, "reports")
        os.makedirs(os.path.join(self.root, "project"))
        self.outside = os.path.join(self.tmp.name, "outside.html")
        self.report = os.path.join(self.root, "project", "report.html")
        for path in (self.outside, self.report):
            open(path, "w").close()
        os.symlink(self.outside, os.path.join(self.root, "escape.html"))
        self.port = free_port()
        self.server = subprocess.Popen([sys.executable, "-I", HANDLER, str(self.port), self.root])
        for _ in range(50):
            try:
                socket.create_connection(("127.0.0.1", self.port)).close()
                break
            except OSError:
                time.sleep(0.1)

    def tearDown(self) -> None:
        self.server.terminate()
        self.server.wait()
        self.tmp.cleanup()

    def delete(self, raw_path: str) -> int:
        conn = http.client.HTTPConnection("127.0.0.1", self.port)
        conn.request("DELETE", raw_path)
        status = conn.getresponse().status
        conn.close()
        return status

    def test_deletes_a_report_inside_root(self) -> None:
        self.assertEqual(self.delete("/project/report.html"), 204)
        self.assertFalse(os.path.exists(self.report))

    def test_refuses_paths_outside_root(self) -> None:
        for raw in ("/../outside.html", "/%2e%2e/outside.html", "/project/..%2f..%2foutside.html", "/escape.html"):
            with self.subTest(raw=raw):
                self.assertEqual(self.delete(raw), 404)
        self.assertTrue(os.path.exists(self.outside))

    def test_refuses_directories_and_root(self) -> None:
        for raw in ("/", "/project", "/project/"):
            with self.subTest(raw=raw):
                self.assertEqual(self.delete(raw), 404)
        self.assertTrue(os.path.isdir(os.path.join(self.root, "project")))

    def test_rejects_other_methods(self) -> None:
        conn = http.client.HTTPConnection("127.0.0.1", self.port)
        conn.request("GET", "/project/report.html")
        self.assertEqual(conn.getresponse().status, 501)
        conn.close()


if __name__ == "__main__":
    unittest.main()
