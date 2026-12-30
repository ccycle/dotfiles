import http.server
import json
import os
import sys

API_PREFIX = "/api/jobs/"
CHOICE_SUFFIX = "/choice"
MAX_BODY_BYTES = 4096


class ToggleHandler(http.server.BaseHTTPRequestHandler):
    flag_dir: str
    jobs: list[dict]
    page: bytes

    def send_body(self, status: int, content_type: str, body: bytes) -> None:
        self.send_response(status)
        self.send_header("Content-Type", content_type)
        self.send_header("Content-Length", str(len(body)))
        self.send_header("Cache-Control", "no-store")
        self.end_headers()
        self.wfile.write(body)

    def flag(self, name: str) -> str:
        return os.path.join(self.flag_dir, f"{name}.disabled")

    def choice_file(self, name: str) -> str:
        return os.path.join(self.flag_dir, f"{name}.choice")

    def find_job(self, name: str) -> dict | None:
        for job in self.jobs:
            if job["name"] == name:
                return job
        return None

    def selected_choice(self, job: dict) -> str | None:
        choice = job.get("choice")
        if choice is None:
            return None
        allowed = {opt["value"] for opt in choice["options"]}
        try:
            with open(self.choice_file(job["name"]), encoding="utf-8") as f:
                saved = f.read().strip()
        except OSError:
            return choice["default"]
        return saved if saved in allowed else choice["default"]

    def send_jobs(self) -> None:
        listing = []
        for job in self.jobs:
            entry = dict(job, enabled=not os.path.exists(self.flag(job["name"])))
            if job.get("choice") is not None:
                entry["selected"] = self.selected_choice(job)
            listing.append(entry)
        self.send_body(200, "application/json", json.dumps(listing).encode())

    def known_job(self) -> str | None:
        if not self.path.startswith(API_PREFIX):
            return None
        name = self.path[len(API_PREFIX):]
        return name if self.find_job(name) is not None else None

    def do_GET(self) -> None:
        if self.path == "/api/jobs":
            self.send_jobs()
        else:
            self.send_body(200, "text/html; charset=utf-8", self.page)

    def handle_choice_put(self, name: str) -> None:
        job = self.find_job(name)
        if job is None or job.get("choice") is None:
            self.send_body(404, "text/plain", b"not found")
            return
        try:
            length = int(self.headers.get("Content-Length", "0"))
        except ValueError:
            self.send_body(400, "text/plain", b"invalid content length")
            return
        if length <= 0 or length > MAX_BODY_BYTES:
            self.send_body(400, "text/plain", b"invalid body length")
            return
        raw = self.rfile.read(length)
        try:
            payload = json.loads(raw.decode("utf-8"))
        except (UnicodeDecodeError, json.JSONDecodeError):
            self.send_body(400, "text/plain", b"invalid json")
            return
        value = payload.get("value") if isinstance(payload, dict) else None
        allowed = {opt["value"] for opt in job["choice"]["options"]}
        if not isinstance(value, str) or value not in allowed:
            self.send_body(400, "text/plain", b"invalid choice")
            return
        os.makedirs(self.flag_dir, exist_ok=True)
        target = self.choice_file(name)
        tmp = f"{target}.tmp.{os.getpid()}"
        with open(tmp, "w", encoding="utf-8") as f:
            f.write(value + "\n")
        os.replace(tmp, target)
        self.send_jobs()

    def do_PUT(self) -> None:
        if self.path.startswith(API_PREFIX) and self.path.endswith(CHOICE_SUFFIX):
            name = self.path[len(API_PREFIX):-len(CHOICE_SUFFIX)]
            self.handle_choice_put(name)
            return
        name = self.known_job()
        if name is None:
            self.send_body(404, "text/plain", b"not found")
            return
        try:
            os.unlink(self.flag(name))
        except FileNotFoundError:
            pass
        self.send_jobs()

    def do_DELETE(self) -> None:
        name = self.known_job()
        if name is None:
            self.send_body(404, "text/plain", b"not found")
            return
        os.makedirs(self.flag_dir, exist_ok=True)
        open(self.flag(name), "a").close()
        self.send_jobs()


def main() -> None:
    port, flag_dir, jobs_path, page_path = sys.argv[1:5]
    ToggleHandler.flag_dir = flag_dir
    with open(jobs_path) as f:
        ToggleHandler.jobs = json.load(f)
    with open(page_path, "rb") as f:
        ToggleHandler.page = f.read()
    http.server.HTTPServer(("127.0.0.1", int(port)), ToggleHandler).serve_forever()


if __name__ == "__main__":
    main()
