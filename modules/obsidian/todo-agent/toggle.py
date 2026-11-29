import http.server
import json
import os
import sys


class ToggleHandler(http.server.BaseHTTPRequestHandler):
    disabled_flag: str
    page: bytes

    def send_body(self, status: int, content_type: str, body: bytes) -> None:
        self.send_response(status)
        self.send_header("Content-Type", content_type)
        self.send_header("Content-Length", str(len(body)))
        self.send_header("Cache-Control", "no-store")
        self.end_headers()
        self.wfile.write(body)

    def send_state(self) -> None:
        enabled = not os.path.exists(self.disabled_flag)
        self.send_body(200, "application/json", json.dumps({"enabled": enabled}).encode())

    def do_GET(self) -> None:
        if self.path == "/":
            self.send_body(200, "text/html; charset=utf-8", self.page)
        elif self.path == "/enabled":
            self.send_state()
        else:
            self.send_body(404, "text/plain", b"not found")

    def do_PUT(self) -> None:
        if self.path != "/enabled":
            self.send_body(404, "text/plain", b"not found")
            return
        try:
            os.unlink(self.disabled_flag)
        except FileNotFoundError:
            pass
        self.send_state()

    def do_DELETE(self) -> None:
        if self.path != "/enabled":
            self.send_body(404, "text/plain", b"not found")
            return
        os.makedirs(os.path.dirname(self.disabled_flag), exist_ok=True)
        open(self.disabled_flag, "a").close()
        self.send_state()


def main() -> None:
    port, disabled_flag, page_path = sys.argv[1], sys.argv[2], sys.argv[3]
    ToggleHandler.disabled_flag = disabled_flag
    with open(page_path, "rb") as f:
        ToggleHandler.page = f.read()
    http.server.HTTPServer(("127.0.0.1", int(port)), ToggleHandler).serve_forever()


if __name__ == "__main__":
    main()
