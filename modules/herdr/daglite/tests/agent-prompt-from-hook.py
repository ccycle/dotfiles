#!/usr/bin/env python3
import fcntl
import json
import os
import pty
import select
import shutil
import signal
import struct
import subprocess
import tempfile
import termios
import time
from pathlib import Path

NUDGE = "nudge-from-plugin-hook"

FAKE_AGENT = r"""
screen() { printf '\033[2J\033[H%s' "$1"; }
screen '✳ Thinking…'
sleep 3
while :; do
  screen '❯ '
  IFS= read -r line || exit 0
  printf '%s\n' "$line" >> "$1"
  screen '✳ Thinking…'
  sleep 3
done
"""

HOOK = r"""
set -u
log=$1
printf 'event: %s\n' "$HERDR_PLUGIN_EVENT_JSON" >> "$log"
env | grep '^HERDR_' | grep -v EVENT_JSON | sort >> "$log"
status=$(printf '%s' "$HERDR_PLUGIN_EVENT_JSON" | jq -r .data.agent_status)
pane=$(printf '%s' "$HERDR_PLUGIN_EVENT_JSON" | jq -r .data.pane_id)
[ "$status" = idle ] || exit 0
mkdir "$log.sent" 2>/dev/null || exit 0
printf '$ %s agent prompt %s %s\n' "$HERDR_BIN_PATH" "$pane" "$2" >> "$log"
"$HERDR_BIN_PATH" agent prompt "$pane" "$2" >> "$log" 2>&1
printf 'exit status: %s\n' "$?" >> "$log"
"""


def run(environment, *arguments):
    result = subprocess.run(["herdr", *arguments], env=environment, capture_output=True, text=True, timeout=30)
    print(f"$ herdr {' '.join(arguments)}\n{result.stdout}{result.stderr}exit status: {result.returncode}\n")
    return result


def wait_for(predicate, seconds):
    deadline = time.monotonic() + seconds
    while time.monotonic() < deadline:
        if predicate():
            return True
        time.sleep(0.2)
    return False


def experiment(directory, environment):
    bash = Path(shutil.which("bash")).resolve()
    (directory / "bin").mkdir()
    shutil.copy(bash, directory / "bin/claude")
    (directory / "fake.sh").write_text(FAKE_AGENT)
    plugin = directory / "plugin"
    plugin.mkdir()
    (plugin / "hook.sh").write_text(HOOK)
    log, received = directory / "hook.log", directory / "received.txt"
    (plugin / "herdr-plugin.toml").write_text(
        'id = "prompt-probe"\nname = "Prompt probe"\nversion = "0.1.0"\n'
        'min_herdr_version = "0.9.5"\nplatforms = ["macos", "linux"]\n\n'
        f'[[events]]\non = "pane.agent_status_changed"\ncommand = ["{bash}", "./hook.sh", "{log}", "{NUDGE}"]\n'
    )
    run(environment, "plugin", "link", str(plugin))
    client, terminal = pty.fork()
    if client == 0:
        try:
            fcntl.ioctl(0, termios.TIOCSWINSZ, struct.pack("HHHH", 40, 140, 0, 0))
            os.chdir(directory)
            os.execvpe("herdr", ["herdr", "--session", directory.name], environment)
        finally:
            os._exit(127)
    try:
        deadline = time.monotonic() + 4
        while (remaining := deadline - time.monotonic()) > 0:
            if select.select([terminal], [], [], remaining)[0]:
                os.read(terminal, 65536)
        pane = json.loads(run(environment, "pane", "list").stdout)["result"]["panes"][0]["pane_id"]
        run(environment, "pane", "run", pane, f"{directory}/bin/claude {directory}/fake.sh {received}")
        delivered = wait_for(lambda: received.exists() and NUDGE in received.read_text(), 30)
        run(environment, "agent", "get", pane)
        run(environment, "plugin", "log", "list", "--plugin", "prompt-probe")
        print(f"--- {log.name}\n{log.read_text() if log.exists() else '(missing)'}")
        print(f"--- {received.name}\n{received.read_text() if received.exists() else '(missing)'}")
        print("RESULT:", "the hook's prompt reached the idle agent" if delivered else "NOT delivered")
        return delivered
    finally:
        run(environment, "server", "stop")
        os.close(terminal)
        os.kill(client, signal.SIGKILL)
        os.waitpid(client, 0)


def main():
    directory = Path(tempfile.mkdtemp(prefix="hp-", dir="/private/tmp"))
    environment = {
        "HOME": str(directory),
        "XDG_CONFIG_HOME": str(directory / ".config"),
        "XDG_STATE_HOME": str(directory / ".state"),
        "PATH": os.environ["PATH"],
        "USER": os.environ["USER"],
        "SHELL": "/bin/sh",
        "TERM": "xterm-256color",
        "LANG": "en_US.UTF-8",
        "HERDR_SESSION": directory.name,
    }
    (directory / ".profile").write_text(f"export PATH='{os.environ['PATH']}'\n")
    print(f"herdr {subprocess.run(['herdr', '--version'], capture_output=True, text=True).stdout}")
    try:
        delivered = experiment(directory, environment)
    finally:
        shutil.rmtree(directory)
    raise SystemExit(0 if delivered else 1)


if __name__ == "__main__":
    main()
