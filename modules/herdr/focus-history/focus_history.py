import fcntl
import json
import socket
import subprocess
import sys
import time
from contextlib import contextmanager
from pathlib import Path

STATE_FILE = Path.home() / ".local/state/herdr/focus-history.json"
LOG_FILE = Path.home() / "Library/Logs/herdr-focus-history.log"
STACK_LIMIT = 200
EXPECTED_EVENT_TTL_SECONDS = 5
RECONNECT_SECONDS = 2


class History:
    def __init__(self, stack=None, index=-1, expected=None, clock=time.time):
        self.stack = list(stack or [])
        self.index = index
        self.expected = [list(entry) for entry in expected or []]
        self.clock = clock

    def expect(self, pane_id):
        self.expected.append([pane_id, self.clock() + EXPECTED_EVENT_TTL_SECONDS])

    def consume_expected(self, pane_id):
        now = self.clock()
        self.expected = [entry for entry in self.expected if entry[1] > now]
        for position, (expected_pane, _) in enumerate(self.expected):
            if expected_pane == pane_id:
                del self.expected[position]
                return True
        return False

    def visit(self, pane_id):
        if self.consume_expected(pane_id):
            return
        if self.index >= 0 and self.stack[self.index] == pane_id:
            return
        del self.stack[self.index + 1 :]
        self.stack.append(pane_id)
        del self.stack[:-STACK_LIMIT]
        self.index = len(self.stack) - 1

    def step(self, direction, is_alive):
        i = self.index + direction
        while 0 <= i < len(self.stack):
            if is_alive(self.stack[i]):
                self.index = i
                return self.stack[i]
            i += direction
        return None

    def to_dict(self):
        return {"stack": self.stack, "index": self.index, "expected": self.expected}


@contextmanager
def locked_history(reset=False):
    STATE_FILE.parent.mkdir(parents=True, exist_ok=True)
    with open(STATE_FILE, "a+") as f:
        fcntl.flock(f, fcntl.LOCK_EX)
        f.seek(0)
        raw = f.read()
        history = History(**json.loads(raw)) if raw and not reset else History()
        yield history
        f.seek(0)
        f.truncate()
        json.dump(history.to_dict(), f)


def socket_path():
    result = subprocess.run(
        ["herdr", "status", "server"], capture_output=True, text=True
    )
    for line in result.stdout.splitlines():
        fields = line.split()
        if len(fields) == 2 and fields[0] == "socket:":
            return fields[1]
    raise RuntimeError(f"no socket path in 'herdr status server': {result.stderr.strip()}")


def connect(request):
    sock = socket.socket(socket.AF_UNIX)
    sock.connect(socket_path())
    stream = sock.makefile("rw")
    stream.write(json.dumps(request) + "\n")
    stream.flush()
    return stream


def call(method, params):
    with connect({"id": method, "method": method, "params": params}) as stream:
        response = json.loads(stream.readline())
    if "error" in response:
        raise RuntimeError(f"{method}: {response['error']}")
    return response["result"]


def pane_ids_and_focused():
    panes = call("pane.list", {})["panes"]
    focused = [p["pane_id"] for p in panes if p["focused"]]
    return {p["pane_id"] for p in panes}, focused


def watch_once():
    with connect(
        {
            "id": "subscribe",
            "method": "events.subscribe",
            "params": {"subscriptions": [{"type": "pane.focused"}]},
        }
    ) as stream:
        ack = json.loads(stream.readline())
        if "error" in ack:
            raise RuntimeError(f"events.subscribe: {ack['error']}")
        with locked_history(reset=True) as history:
            for pane_id in pane_ids_and_focused()[1]:
                history.visit(pane_id)
        for line in stream:
            event = json.loads(line)
            if event.get("event") == "pane_focused":
                with locked_history() as history:
                    history.visit(event["data"]["pane_id"])
    raise RuntimeError("herdr closed the event stream")


def watch():
    while True:
        try:
            watch_once()
        except (OSError, RuntimeError, ValueError) as error:
            print(error, file=sys.stderr, flush=True)
        time.sleep(RECONNECT_SECONDS)


def log_move(direction, before, after, target):
    LOG_FILE.parent.mkdir(parents=True, exist_ok=True)
    name = "back" if direction < 0 else "forward"
    outcome = f"target={target}" if target is not None else "no live pane"
    stamp = time.strftime("%Y-%m-%dT%H:%M:%S%z")
    with open(LOG_FILE, "a") as f:
        f.write(f"{stamp} {name} index {before}->{after} {outcome}\n")


def move(direction):
    with locked_history() as history:
        alive, focused = pane_ids_and_focused()
        before = history.index
        target = history.step(direction, alive.__contains__)
        log_move(direction, before, history.index, target)
        if target is not None:
            call("pane.focus", {"pane_id": target})
            if target not in focused:
                history.expect(target)


COMMANDS = {"watch": watch, "back": lambda: move(-1), "forward": lambda: move(1)}

if __name__ == "__main__":
    if len(sys.argv) != 2 or sys.argv[1] not in COMMANDS:
        sys.exit(f"usage: herdr-focus-history {'|'.join(COMMANDS)}")
    COMMANDS[sys.argv[1]]()
