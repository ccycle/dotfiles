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

JOBS = [
    {"name": "backup", "description": "nightly backup", "calendar": [{"Hour": 3, "Minute": 0}], "interval": None},
    {"name": "report", "description": "daily report", "calendar": None, "interval": 86400},
]


def free_port() -> int:
    with socket.socket() as s:
        s.bind(("127.0.0.1", 0))
        return s.getsockname()[1]


class ToggleHandlerTest(unittest.TestCase):
    def setUp(self) -> None:
        self.tmp = tempfile.TemporaryDirectory()
        self.flag_dir = os.path.join(self.tmp.name, "state", "scheduled-jobs")
        jobs_file = os.path.join(self.tmp.name, "jobs.json")
        with open(jobs_file, "w") as f:
            json.dump(JOBS, f)
        self.port = free_port()
        self.server = subprocess.Popen(
            [sys.executable, "-I", HANDLER, str(self.port), self.flag_dir, jobs_file, PAGE]
        )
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

    def states(self) -> dict[str, bool]:
        status, body = self.request("GET", "/api/jobs")
        self.assertEqual(status, 200)
        return {job["name"]: job["enabled"] for job in json.loads(body)}

    def test_lists_every_job_enabled_with_its_schedule(self) -> None:
        status, body = self.request("GET", "/api/jobs")
        self.assertEqual(status, 200)
        jobs = json.loads(body)
        self.assertEqual([j["name"] for j in jobs], ["backup", "report"])
        self.assertEqual(jobs[0]["calendar"], [{"Hour": 3, "Minute": 0}])
        self.assertEqual(jobs[1]["interval"], 86400)
        self.assertTrue(all(j["enabled"] for j in jobs))

    def test_delete_pauses_only_that_job_and_put_resumes_it(self) -> None:
        status, _ = self.request("DELETE", "/api/jobs/backup")
        self.assertEqual(status, 200)
        self.assertEqual(self.states(), {"backup": False, "report": True})
        self.assertTrue(os.path.exists(os.path.join(self.flag_dir, "backup.disabled")))
        status, _ = self.request("PUT", "/api/jobs/backup")
        self.assertEqual(status, 200)
        self.assertEqual(self.states(), {"backup": True, "report": True})

    def test_repeated_calls_are_idempotent(self) -> None:
        self.request("PUT", "/api/jobs/report")
        self.request("DELETE", "/api/jobs/report")
        self.request("DELETE", "/api/jobs/report")
        self.assertEqual(self.states(), {"backup": True, "report": False})

    def test_unknown_or_traversing_names_touch_nothing(self) -> None:
        for path in ("/api/jobs/unknown", "/api/jobs/../backup", "/api/jobs/backup/x", "/api/jobs/"):
            for method in ("PUT", "DELETE"):
                status, _ = self.request(method, path)
                self.assertEqual(status, 404, f"{method} {path}")
        self.assertFalse(os.path.exists(self.flag_dir) and os.listdir(self.flag_dir))

    def test_serves_page_at_any_other_path(self) -> None:
        for path in ("/", "/index", "/index.html?x=1"):
            status, body = self.request("GET", path)
            self.assertEqual(status, 200, path)
            self.assertIn(b"/api/jobs", body)


if __name__ == "__main__":
    unittest.main()
