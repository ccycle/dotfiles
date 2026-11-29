import http.server
import json
import os
import sys

API_PREFIX = "/api/jobs/"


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

    def send_jobs(self) -> None:
        listing = [dict(job, enabled=not os.path.exists(self.flag(job["name"]))) for job in self.jobs]
        self.send_body(200, "application/json", json.dumps(listing).encode())

    def known_job(self) -> str | None:
        if not self.path.startswith(API_PREFIX):
            return None
        name = self.path[len(API_PREFIX):]
        return name if any(job["name"] == name for job in self.jobs) else None

    def do_GET(self) -> None:
        if self.path == "/api/jobs":
            self.send_jobs()
        else:
            self.send_body(200, "text/html; charset=utf-8", self.page)

    def do_PUT(self) -> None:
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
