#!/usr/bin/env python3
import json
import os
import shutil
import subprocess
import tempfile
import time
from pathlib import Path

SCREENS = {
    "working": "✳ Thinking…",
    "idle": "❯ ",
    "blocked": "Do you want to proceed?\n❯ 1. Yes\n  2. No\nEnter to confirm · Esc to cancel",
}

FAKE_AGENT = r"""
ctl=$1 received=$2
shown=
while :; do
  state=$(cat "$ctl")
  if [ "$state" != "$shown" ]; then
    printf '\033[2J\033[H%s' "$(cat "$ctl.screen")"
    shown=$state
  fi
  if IFS= read -r -t 0.3 part; then
    printf '%s\t%s\n' "$state" "$pending$part" >> "$received"
    pending=
  else
    pending=$pending$part
  fi
done
"""


def herdr(environment, *arguments):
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


def status(environment, pane):
    result = subprocess.run(["herdr", "agent", "get", pane], env=environment, capture_output=True, text=True)
    try:
        return json.loads(result.stdout)["result"]["agent"]["agent_status"]
    except (ValueError, KeyError, TypeError):
        return None


def experiment(directory, environment):
    bash = Path(shutil.which("bash")).resolve()
    (directory / "bin").mkdir()
    shutil.copy(bash, directory / "bin/claude")
    (directory / "fake.sh").write_text(FAKE_AGENT)
    ctl, received = directory / "ctl", directory / "received.txt"
    received.touch()

    def show(state):
        (directory / "ctl.screen").write_text(SCREENS[state])
        ctl.write_text(state)

    show("working")
    server = subprocess.Popen(["herdr", "server"], env=environment, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    try:
        wait_for(lambda: herdr(environment, "workspace", "list").returncode == 0, 10)
        created = herdr(environment, "workspace", "create", "--cwd", str(directory), "--label", "probe", "--no-focus")
        pane = json.loads(created.stdout)["result"]["root_pane"]["pane_id"]
        herdr(environment, "pane", "run", pane, f"{directory}/bin/claude {directory}/fake.sh {ctl} {received}")
        results = {}
        for state in ["working", "blocked", "idle"]:
            show(state)
            if not wait_for(lambda: status(environment, pane) == state, 15):
                print(f"agent never reported {state}; last status {status(environment, pane)}")
                return False
            text = f"comment-while-{state}"
            prompt = herdr(environment, "agent", "prompt", pane, text)
            arrived = wait_for(lambda: text in received.read_text(), 5)
            results[state] = (prompt.returncode, arrived)
        print(f"--- {received.name}\n{received.read_text()}")
        for state, (code, arrived) in results.items():
            print(f"RESULT {state}: prompt exit {code}, text {'reached' if arrived else 'did NOT reach'} the agent's input")
        return True
    finally:
        herdr(environment, "server", "stop")
        server.wait(timeout=10)


def main():
    directory = Path(tempfile.mkdtemp(prefix="ab-", dir="/private/tmp"))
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
    try:
        ok = experiment(directory, environment)
    finally:
        shutil.rmtree(directory)
    raise SystemExit(0 if ok else 1)


if __name__ == "__main__":
    main()
