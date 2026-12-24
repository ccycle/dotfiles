#!/usr/bin/env python3
import argparse
import codecs
import fcntl
import json
import os
import pty
import re
import select
import shlex
import shutil
import signal
import socket
import struct
import tempfile
import termios
import time
import unicodedata
from pathlib import Path

ROWS, COLUMNS = 40, 140
ESCAPE = re.compile(
    r"\x1b(?:\[([0-?]*)[ -/]*([@-~])|[\]P_^X].*?(?:\x07|\x1b\\)|[ -/]*[0-~])|([\r\n\b])|([^\x00-\x1f\x7f])",
    re.DOTALL,
)


def keys(text):
    return codecs.decode(text.encode("latin-1", "backslashreplace"), "unicode_escape").encode()


def render(output):
    grid = [[" "] * COLUMNS for _ in range(ROWS)]
    row = column = 0
    for params, final, control, char in ESCAPE.findall(output.decode("utf-8", "replace")):
        numbers = [int(part) if part.isdigit() else 0 for part in params.split(";")]
        count = max(numbers[0], 1)
        if char:
            width = 2 if unicodedata.east_asian_width(char) in "WF" else 1
            if row < ROWS and column + width <= COLUMNS:
                grid[row][column : column + width] = [char, ""][:width]
            column += width
        elif control == "\r":
            column = 0
        elif control == "\n":
            row += 1
        elif control == "\b":
            column -= 1
        elif final in ("H", "f"):
            row, column = count - 1, max((numbers + [1])[1], 1) - 1
        elif final == "G":
            column = count - 1
        elif final in ("A", "B"):
            row += count if final == "B" else -count
        elif final in ("C", "D"):
            column += count if final == "C" else -count
        elif final == "J" and numbers[0] in (2, 3):
            grid = [[" "] * COLUMNS for _ in range(ROWS)]
        elif final == "K" and row < ROWS:
            start, end = {0: (column, COLUMNS), 1: (0, column + 1), 2: (0, COLUMNS)}[numbers[0]]
            grid[row][start:end] = [" "] * len(grid[row][start:end])
    return "\n".join("".join(line).rstrip() for line in grid).rstrip()


def drain(terminal, output, seconds):
    deadline = time.monotonic() + seconds
    while (remaining := deadline - time.monotonic()) > 0:
        if select.select([terminal], [], [], remaining)[0]:
            try:
                chunk = os.read(terminal, 65536)
            except OSError:
                chunk = b""
            if not chunk:
                raise RuntimeError(f"herdr exited:\n{render(bytes(output))}")
            output.extend(chunk)


def call(path, method):
    with socket.socket(socket.AF_UNIX) as sock:
        sock.settimeout(10)
        sock.connect(str(path))
        with sock.makefile("rw") as stream:
            stream.write(json.dumps({"id": method, "method": method, "params": {}}) + "\n")
            stream.flush()
            response = json.loads(stream.readline())
    if "error" in response:
        raise RuntimeError(f"{method}: {response['error']['message']}")
    return response["result"]


def listening(path):
    with socket.socket(socket.AF_UNIX) as sock:
        return sock.connect_ex(str(path)) == 0


def stop_server(directory, server_socket):
    if not server_socket.resolve().is_relative_to(directory):
        raise RuntimeError(f"refusing to stop a server outside {directory}: {server_socket}")
    if not listening(server_socket):
        return
    call(server_socket, "server.stop")
    deadline = time.monotonic() + 10
    while listening(server_socket):
        if time.monotonic() > deadline:
            raise RuntimeError(f"test server still listening, directory kept: {server_socket}")
        time.sleep(0.1)


def report(snapshot):
    for kind in ("workspace", "tab", "pane"):
        print(f"focused {kind}: {snapshot[f'focused_{kind}_id']}")
    for tab in snapshot["tabs"]:
        print(f"tab {tab['tab_id']} label={tab['label']!r} panes={tab['pane_count']}")
    for pane in snapshot["panes"]:
        print(f"pane {pane['pane_id']} tab={pane['tab_id']} cwd={pane['cwd']}")


def drive(directory, arguments):
    config_directory = directory / ".config/herdr"
    config_directory.mkdir(parents=True)
    shutil.copy(arguments.config, config_directory / "config.toml")
    (config_directory / "scripts").symlink_to(arguments.config.resolve().parent)
    (directory / ".profile").write_text(f"export PATH={shlex.quote(os.environ['PATH'])}\n")
    session = directory.name
    server_socket = config_directory / "sessions" / session / "herdr.sock"
    environment = {
        "HOME": str(directory),
        "XDG_CONFIG_HOME": str(directory / ".config"),
        "PATH": os.environ["PATH"],
        "SHELL": "/bin/sh",
        "TERM": "xterm-256color",
        "LANG": "en_US.UTF-8",
    }
    client, terminal = pty.fork()
    if client == 0:
        try:
            fcntl.ioctl(0, termios.TIOCSWINSZ, struct.pack("HHHH", ROWS, COLUMNS, 0, 0))
            os.chdir(arguments.workdir)
            os.execvpe("herdr", ["herdr", "--session", session], environment)
        finally:
            os._exit(127)
    output = bytearray()
    try:
        drain(terminal, output, 4)
        for text in arguments.inputs:
            os.write(terminal, keys(text))
            drain(terminal, output, arguments.wait)
        report(call(server_socket, "session.snapshot")["snapshot"])
        if arguments.screen:
            print(render(bytes(output)))
    finally:
        try:
            stop_server(directory, server_socket)
        finally:
            os.close(terminal)
            os.kill(client, signal.SIGKILL)
            os.waitpid(client, 0)


def interrupted(number, frame):
    raise SystemExit(128 + number)


def main():
    parser = argparse.ArgumentParser(description="Send keys to a throwaway herdr session and print its state.")
    parser.add_argument("--screen", action="store_true", help="also print the last screen as text")
    parser.add_argument("--wait", type=float, default=1.5, help="seconds to wait after each input")
    parser.add_argument("config", type=Path, help="herdr config.toml; its directory becomes ~/.config/herdr/scripts")
    parser.add_argument("workdir", type=Path)
    parser.add_argument("inputs", nargs="*", help=r"keys or text, with Python escapes such as \x02 and \r")
    arguments = parser.parse_args()
    signal.signal(signal.SIGTERM, interrupted)
    signal.signal(signal.SIGHUP, interrupted)
    directory = Path(tempfile.mkdtemp(prefix="hd-", dir="/private/tmp"))
    print(f"directory: {directory}", flush=True)
    try:
        drive(directory, arguments)
    finally:
        if not listening(directory / ".config/herdr/sessions" / directory.name / "herdr.sock"):
            shutil.rmtree(directory)


if __name__ == "__main__":
    main()
