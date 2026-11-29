import http.server
import os
import sys
import urllib.parse


def resolve_deletable(root: str, request_path: str) -> str | None:
    relative = urllib.parse.unquote(urllib.parse.urlsplit(request_path).path).lstrip("/")
    candidate = os.path.join(root, relative)
    target = os.path.realpath(candidate)
    if os.path.commonpath([root, target]) != root or target == root:
        return None
    if os.path.islink(candidate) or not os.path.isfile(target):
        return None
    return target


class DeleteHandler(http.server.BaseHTTPRequestHandler):
    root: str

    def do_DELETE(self) -> None:
        target = resolve_deletable(self.root, self.path)
        if target is None:
            self.send_response(404)
        else:
            os.unlink(target)
            self.send_response(204)
        self.end_headers()


def main() -> None:
    port, root = sys.argv[1], sys.argv[2]
    DeleteHandler.root = os.path.realpath(root)
    http.server.HTTPServer(("127.0.0.1", int(port)), DeleteHandler).serve_forever()


if __name__ == "__main__":
    main()
