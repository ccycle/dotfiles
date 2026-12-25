import json
import os
import socketserver
import stat
import subprocess
import sys
import tempfile
import threading
import time
import unittest
from pathlib import Path

SCRIPT = Path(os.environ["PYTHONPATH"]) / "focus_history.py"
EVENT_DELAY_SECONDS = 0.6


class FakeHerdr:
    def __init__(self, socket_path, panes, focused):
        self.panes = panes
        self.focused = focused
        self.subscribers = []
        self.lock = threading.Lock()
        fake = self

        class Handler(socketserver.StreamRequestHandler):
            def handle(self):
                request = json.loads(self.rfile.readline())
                method = request["method"]
                if method == "pane.list":
                    panes = [
                        {"pane_id": p, "focused": p == fake.focused} for p in fake.panes
                    ]
                    self.reply(request, {"type": "pane_list", "panes": panes})
                elif method == "pane.focus":
                    pane_id = request["params"]["pane_id"]
                    fake.focused = pane_id
                    self.reply(request, {"type": "pane_info"})
                    threading.Timer(
                        EVENT_DELAY_SECONDS, fake.emit_focus, [pane_id]
                    ).start()
                elif method == "events.subscribe":
                    self.reply(request, {"type": "subscription_started"})
                    with fake.lock:
                        fake.subscribers.append(self.wfile)
                    while self.rfile.readline():
                        pass

            def reply(self, request, result):
                self.wfile.write(json.dumps({"id": request["id"], "result": result}).encode() + b"\n")
                self.wfile.flush()

        class Server(socketserver.ThreadingUnixStreamServer):
            daemon_threads = True

        self.server = Server(socket_path, Handler)
        threading.Thread(target=self.server.serve_forever, daemon=True).start()

    def emit_focus(self, pane_id):
        line = json.dumps(
            {"event": "pane_focused", "data": {"type": "pane_focused", "pane_id": pane_id, "workspace_id": "w"}}
        ).encode() + b"\n"
        with self.lock:
            for subscriber in self.subscribers:
                subscriber.write(line)
                subscriber.flush()

    def user_focus(self, pane_id):
        self.focused = pane_id
        self.emit_focus(pane_id)

    def stop(self):
        self.server.shutdown()
        self.server.server_close()


class PipelineTest(unittest.TestCase):
    def setUp(self):
        self.dir = tempfile.TemporaryDirectory(dir="/tmp")
        root = Path(self.dir.name)
        bin_dir = root / "bin"
        bin_dir.mkdir()
        self.socket_path = str(root / "h.sock")
        fake_herdr = bin_dir / "herdr"
        fake_herdr.write_text(f"#!/bin/sh\necho 'status: running'\necho 'socket: {self.socket_path}'\n")
        fake_herdr.chmod(fake_herdr.stat().st_mode | stat.S_IEXEC)
        (root / "home").mkdir()
        self.env = {
            "PATH": f"{bin_dir}:{os.environ['PATH']}",
            "HOME": str(root / "home"),
        }
        self.state_file = root / "home/.local/state/herdr/focus-history.json"
        self.herdr = FakeHerdr(self.socket_path, ["a", "b", "c"], "a")
        self.watcher = subprocess.Popen(
            [sys.executable, "-I", "-B", str(SCRIPT), "watch"], env=self.env
        )
        self.addCleanup(self.cleanup)
        self.wait_for(lambda: self.herdr.subscribers and self.state()["stack"] == ["a"])

    def cleanup(self):
        self.watcher.kill()
        self.watcher.wait()
        self.herdr.stop()
        self.dir.cleanup()

    def state(self):
        raw = self.state_file.read_text() if self.state_file.exists() else ""
        return json.loads(raw) if raw else {"stack": [], "index": -1}

    def wait_for(self, condition, timeout=5):
        deadline = time.time() + timeout
        while time.time() < deadline:
            try:
                if condition():
                    return
            except (ValueError, KeyError):
                pass
            time.sleep(0.05)
        self.fail("condition not reached in time")

    def command(self, name):
        subprocess.run(
            [sys.executable, "-I", "-B", str(SCRIPT), name], env=self.env, check=True
        )

    def build_stack(self):
        for pane in ["b", "c"]:
            self.herdr.user_focus(pane)
        self.wait_for(lambda: self.state()["stack"] == ["a", "b", "c"])

    def test_back_then_forward_without_delay_leaves_the_stack_unchanged(self):
        self.build_stack()
        self.command("back")
        self.command("forward")
        time.sleep(EVENT_DELAY_SECONDS * 2)
        state = self.state()
        self.assertEqual(state["stack"], ["a", "b", "c"])
        self.assertEqual(state["index"], 2)
        self.assertEqual(self.herdr.focused, "c")

    def test_a_real_focus_change_after_back_is_still_recorded(self):
        self.build_stack()
        self.command("back")
        time.sleep(EVENT_DELAY_SECONDS * 2)
        self.herdr.user_focus("a")
        self.wait_for(lambda: self.state()["stack"] == ["a", "b", "a"])

    def test_reconnect_resets_the_stack_because_old_pane_ids_may_name_other_panes(self):
        self.build_stack()
        self.watcher.kill()
        self.watcher.wait()
        self.watcher = subprocess.Popen(
            [sys.executable, "-I", "-B", str(SCRIPT), "watch"], env=self.env
        )
        self.wait_for(lambda: self.state()["stack"] == ["c"])

    def test_moves_are_logged_because_a_keybinding_command_has_no_visible_stderr(self):
        log = Path(self.env["HOME"]) / "Library/Logs/herdr-focus-history.log"
        self.command("back")
        self.assertIn("back index 0->0 no live pane", log.read_text())
        self.build_stack()
        self.command("back")
        self.assertIn("back index 2->1 target=b", log.read_text())


if __name__ == "__main__":
    unittest.main()
