#!/usr/bin/env python3
import json
import os
import shutil
import subprocess
import sys
import tempfile
import time
from pathlib import Path

DAGLITE = Path(sys.argv[1]).resolve() if len(sys.argv) > 1 else Path(__file__).resolve().parent.parent / "target/debug/daglite"
ARTIFACT = "https://example.test/review/report.html"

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

FAKE_OPEN = """#!/bin/sh
printf '%s\\n' "$*" >> "$(dirname "$0")/../opened.txt"
"""

SCREENS = {
    "idle": "❯ ",
    "blocked": "Do you want to proceed?\n❯ 1. Yes\n  2. No\nEnter to confirm · Esc to cancel",
}


def sh(environment, *arguments, quiet=False):
    result = subprocess.run(list(arguments), env=environment, capture_output=True, text=True, timeout=30)
    if not quiet:
        print(f"$ {' '.join(map(str, arguments))}\n{result.stdout}{result.stderr}exit status: {result.returncode}\n")
    return result


def wait_for(predicate, seconds):
    deadline = time.monotonic() + seconds
    while time.monotonic() < deadline:
        if predicate():
            return True
        time.sleep(0.2)
    return False


def screen(environment, pane):
    return sh(environment, "herdr", "pane", "read", pane, "--source", "visible", quiet=True).stdout


def agent_status(environment, pane):
    result = sh(environment, "herdr", "agent", "get", pane, quiet=True)
    try:
        return json.loads(result.stdout)["result"]["agent"]["agent_status"]
    except (ValueError, KeyError, TypeError):
        return None


def comments(environment):
    events = json.loads(sh(environment, str(DAGLITE), "events", "--json", quiet=True).stdout)
    return [e for e in events if e["kind"] == "issue_commented"]


def experiment(directory, environment):
    bash = Path(shutil.which("bash")).resolve()
    (directory / "bin").mkdir()
    shutil.copy(bash, directory / "bin/claude")
    (directory / "bin/open").write_text(FAKE_OPEN)
    (directory / "bin/open").chmod(0o755)
    (directory / "fake.sh").write_text(FAKE_AGENT)
    ctl, received, opened = directory / "ctl", directory / "received.txt", directory / "opened.txt"
    received.touch()

    def show(state):
        (directory / "ctl.screen").write_text(SCREENS[state])
        ctl.write_text(state)

    show("idle")
    checks = []

    def check(name, ok):
        checks.append((name, ok))
        print(f"CHECK {'PASS' if ok else 'FAIL'}: {name}")

    server = subprocess.Popen(["herdr", "server"], env=environment, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    try:
        wait_for(lambda: sh(environment, "herdr", "workspace", "list", quiet=True).returncode == 0, 10)

        def workspace(label):
            created = sh(environment, "herdr", "workspace", "create", "--cwd", str(directory), "--label", label, "--no-focus", quiet=True)
            return json.loads(created.stdout)["result"]["root_pane"]["pane_id"]

        agent = workspace("agent")
        sh(environment, "herdr", "pane", "run", agent, f"{directory}/bin/claude {directory}/fake.sh {ctl} {received}")
        wait_for(lambda: agent_status(environment, agent) == "idle", 15)

        issue = sh(environment, str(DAGLITE), "issue", "add", "--title", "Review the report", "--human-check", "report reads well").stdout.strip()
        sh(environment, str(DAGLITE), "issue", "edit", issue, "--artifact", ARTIFACT)
        sh(environment, str(DAGLITE), "observe", "runner", "--issue", issue, "--slot", agent, "idle")

        graph = workspace("graph")
        sh(environment, "herdr", "pane", "run", graph, f"{DAGLITE} graph")
        wait_for(lambda: "Review the report" in screen(environment, graph), 10)
        sh(environment, "herdr", "pane", "send-keys", graph, "n", "Enter")
        wait_for(lambda: "Artifact" in screen(environment, graph), 5)
        detail = screen(environment, graph)
        print(f"--- detail after n, Enter\n{detail}")
        check("detail shows the artifact link", ARTIFACT in detail)

        sh(environment, "herdr", "pane", "send-keys", graph, "o")
        check("o runs the opener on the link", wait_for(lambda: opened.exists() and ARTIFACT in opened.read_text(), 5))

        sh(environment, "herdr", "pane", "send-keys", graph, "m")
        wait_for(lambda: "comment (empty cancels):" in screen(environment, graph), 5)
        sh(environment, "herdr", "pane", "send-text", graph, "tighten the intro")
        sh(environment, "herdr", "pane", "send-keys", graph, "Enter")
        delivered = wait_for(lambda: "tighten the intro" in received.read_text(), 10)
        print(f"--- graph after the idle comment\n{screen(environment, graph)}")
        check("the comment reached the idle agent", delivered)
        check("the comment is stored as an event", [c["payload"]["text"] for c in comments(environment)] == ["tighten the intro"])

        show("blocked")
        wait_for(lambda: agent_status(environment, agent) == "blocked", 15)
        sh(environment, "herdr", "pane", "send-keys", graph, "m")
        wait_for(lambda: "comment (empty cancels):" in screen(environment, graph), 5)
        sh(environment, "herdr", "pane", "send-text", graph, "second round")
        sh(environment, "herdr", "pane", "send-keys", graph, "Enter")
        wait_for(lambda: "Comment not sent" in screen(environment, graph), 10)
        refused = screen(environment, graph)
        print(f"--- graph after the blocked comment\n{refused}")
        check("a blocked agent refuses with a status message", "Comment not sent" in refused and "blocked" in refused)
        check("a refused comment reaches no agent and is not stored", "second round" not in received.read_text() and len(comments(environment)) == 1)

        print(f"--- {received.name}\n{received.read_text()}")
        print(f"--- {opened.name}\n{opened.read_text() if opened.exists() else '(missing)'}")
        return all(ok for _, ok in checks)
    finally:
        sh(environment, "herdr", "server", "stop")
        server.wait(timeout=10)


def main():
    directory = Path(tempfile.mkdtemp(prefix="rc-", dir="/private/tmp"))
    path = f"{directory}/bin:{os.environ['PATH']}"
    environment = {
        "HOME": str(directory),
        "XDG_CONFIG_HOME": str(directory / ".config"),
        "XDG_STATE_HOME": str(directory / ".state"),
        "PATH": path,
        "USER": os.environ["USER"],
        "SHELL": "/bin/sh",
        "TERM": "xterm-256color",
        "LANG": "en_US.UTF-8",
        "HERDR_SESSION": directory.name,
    }
    (directory / ".profile").write_text(f"export PATH='{path}'\n")
    try:
        ok = experiment(directory, environment)
    finally:
        shutil.rmtree(directory)
    raise SystemExit(0 if ok else 1)


if __name__ == "__main__":
    main()
