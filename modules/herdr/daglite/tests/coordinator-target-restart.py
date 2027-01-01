#!/usr/bin/env python3
import json
import os
import shutil
import subprocess
import tempfile
import time
from pathlib import Path

FAKE_AGENT = r"""
screen() { printf '\033[2J\033[H%s' "$1"; }
screen '✳ Thinking…'; sleep 2
while :; do
  screen '❯ '
  IFS= read -r line || exit 0
  printf '%s\n' "$line" >> "$1"
  screen '✳ Thinking…'; sleep 2
done
"""


def run(environment, *arguments):
    result = subprocess.run(["herdr", *arguments], env=environment, capture_output=True, text=True, timeout=30)
    print(f"$ herdr {' '.join(arguments)}\n{result.stdout}{result.stderr}exit status: {result.returncode}\n", flush=True)
    return result


def wait_for(predicate, seconds):
    deadline = time.monotonic() + seconds
    while time.monotonic() < deadline:
        if predicate():
            return True
        time.sleep(0.2)
    return False


def agents(environment):
    return json.loads(run(environment, "agent", "list").stdout)["result"]["agents"]


def start_server(environment, directory):
    server = subprocess.Popen(["herdr", "server"], env=environment, cwd=directory, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    wait_for(lambda: "running" in run(environment, "status", "server").stdout, 15)
    return server


def stop_server(environment, server):
    run(environment, "server", "stop")
    server.wait(timeout=20)


def prompt_reaches_top(environment, received, marker):
    wait_for(lambda: any(a.get("name") == "top" and a.get("foreground_cwd") for a in agents(environment)), 30)
    wait_for(lambda: any(a.get("agent_status") in ("idle", "done") for a in agents(environment)), 20)
    return run(environment, "agent", "prompt", "top", marker).returncode == 0 and wait_for(
        lambda: received.exists() and marker in received.read_text(), 15
    )


def give_fake_agent_a_resumable_session(session_file):
    snapshot = json.loads(session_file.read_text())
    for workspace in snapshot["workspaces"]:
        for tab in workspace["tabs"]:
            for pane in tab["panes"].values():
                print("stored pane:", json.dumps(pane))
                pane["agent_session"] = {"agent": "claude", "kind": "id", "source": "herdr:claude", "value": "fake-session"}
                pane["managed_agent_kind"] = "claude"
    session_file.write_text(json.dumps(snapshot))


def experiment(directory, environment):
    received = directory / "received.txt"
    (directory / "bin").mkdir()
    shutil.copy(Path(shutil.which("bash")).resolve(), directory / "bin/claude")
    (directory / "fake.sh").write_text(FAKE_AGENT)
    fake = f"{directory}/bin/claude {directory}/fake.sh {received}"
    (directory / ".profile").write_text(f"export PATH='{environment['PATH']}'\nclaude() {{ {fake}; }}\n")
    results = {}
    server = start_server(environment, directory)
    try:
        created = run(environment, "workspace", "create", "--cwd", str(directory), "--label", "top", "--no-focus")
        workspace = json.loads(created.stdout)["result"]["workspace"]["workspace_id"]
        pane = json.loads(run(environment, "pane", "list", "--workspace", workspace).stdout)["result"]["panes"][0]["pane_id"]
        run(environment, "pane", "run", pane, fake)
        wait_for(lambda: any(a["pane_id"] == pane for a in agents(environment)), 20)
        run(environment, "agent", "rename", pane, "top")
        results["before restart"] = prompt_reaches_top(environment, received, "before-restart ready=[X]")
        stop_server(environment, server)
        give_fake_agent_a_resumable_session(directory / ".config/herdr/sessions" / directory.name / "session.json")
        server = start_server(environment, directory)
        results["after restart"] = prompt_reaches_top(environment, received, "after-restart ready=[Y]")
    finally:
        stop_server(environment, server)
    print(f"--- {received.name}\n{received.read_text() if received.exists() else '(missing)'}")
    print("RESULT:", json.dumps(results))
    return all(results.values())


def main():
    directory = Path(tempfile.mkdtemp(prefix="hc-", dir="/private/tmp"))
    environment = {
        "HOME": str(directory),
        "XDG_CONFIG_HOME": str(directory / ".config"),
        "XDG_STATE_HOME": str(directory / ".state"),
        "PATH": f"{directory}/bin:{os.environ['PATH']}",
        "USER": os.environ["USER"],
        "SHELL": "/bin/sh",
        "TERM": "xterm-256color",
        "LANG": "en_US.UTF-8",
        "HERDR_SESSION": directory.name,
    }
    print(f"herdr {subprocess.run(['herdr', '--version'], capture_output=True, text=True).stdout}")
    try:
        ok = experiment(directory, environment)
    finally:
        shutil.rmtree(directory)
    raise SystemExit(0 if ok else 1)


if __name__ == "__main__":
    main()
