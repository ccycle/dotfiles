import http.client
import json
import os
import socket
import subprocess
import sys
import tempfile
import time
import unittest

MODULE_DIR = os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "..")
HANDLER = os.path.join(MODULE_DIR, "toggle.py")
PAGE = os.path.join(MODULE_DIR, "toggle.html")
SCAN = os.path.join(MODULE_DIR, "scan.sh")


def free_port() -> int:
    with socket.socket() as s:
        s.bind(("127.0.0.1", 0))
        return s.getsockname()[1]


class ToggleHandlerTest(unittest.TestCase):
    def setUp(self) -> None:
        self.tmp = tempfile.TemporaryDirectory()
        self.flag = os.path.join(self.tmp.name, "state", "disabled")
        self.port = free_port()
        self.server = subprocess.Popen([sys.executable, "-I", HANDLER, str(self.port), self.flag, PAGE])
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

    def request(self, method: str, path: str) -> tuple[int, bytes]:
        conn = http.client.HTTPConnection("127.0.0.1", self.port)
        conn.request(method, path)
        res = conn.getresponse()
        body = res.read()
        conn.close()
        return res.status, body

    def enabled(self, method: str) -> bool:
        status, body = self.request(method, "/enabled")
        self.assertEqual(status, 200)
        return json.loads(body)["enabled"]

    def test_starts_enabled_without_flag(self) -> None:
        self.assertTrue(self.enabled("GET"))

    def test_delete_disables_and_put_reenables(self) -> None:
        self.assertFalse(self.enabled("DELETE"))
        self.assertTrue(os.path.exists(self.flag))
        self.assertFalse(self.enabled("GET"))
        self.assertTrue(self.enabled("PUT"))
        self.assertFalse(os.path.exists(self.flag))

    def test_repeated_calls_are_idempotent(self) -> None:
        self.assertTrue(self.enabled("PUT"))
        self.assertFalse(self.enabled("DELETE"))
        self.assertFalse(self.enabled("DELETE"))

    def test_serves_page_at_any_other_path(self) -> None:
        for path in ("/", "/index", "/index.html?x=1"):
            status, body = self.request("GET", path)
            self.assertEqual(status, 200, path)
            self.assertIn(b"/enabled", body)

    def test_other_paths_do_not_touch_flag(self) -> None:
        for method in ("PUT", "DELETE"):
            status, _ = self.request(method, "/enabled/../x")
            self.assertEqual(status, 404)
        self.assertFalse(os.path.exists(self.flag))


class ScanHonorsFlagTest(unittest.TestCase):
    def run_scan(self, flag: str) -> subprocess.CompletedProcess:
        env = {
            "PATH": os.environ["PATH"],
            "HOME": tempfile.gettempdir(),
            "REPO_DIR": "/nonexistent",
            "LLM_URL": "http://127.0.0.1:9",
            "MODEL": "unused",
            "DISABLED_FLAG": flag,
        }
        return subprocess.run(["bash", SCAN], env=env, capture_output=True, text=True)

    def test_disabled_flag_skips_run(self) -> None:
        with tempfile.NamedTemporaryFile() as flag:
            result = self.run_scan(flag.name)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn("disabled", result.stderr)

    def test_missing_flag_proceeds(self) -> None:
        result = self.run_scan("/nonexistent/disabled")
        self.assertEqual(result.returncode, 1)
        self.assertIn("board not found", result.stderr)


if __name__ == "__main__":
    unittest.main()
