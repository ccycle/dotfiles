#!/usr/bin/env python3
import json
import os
import shutil
import subprocess
import sys
import tempfile
import time
from pathlib import Path

FAKE_AGENT = r"""
log=$1; shift
printf 'claude %s (cwd %s)\n' "$*" "$PWD" >> "$log"
screen() { printf '\033[2J\033[H%s' "$1"; }
while :; do
  screen '❯ '
  IFS= read -r line || exit 0
done
"""


def run(environment, program, *arguments, check=True):
    result = subprocess.run([program, *arguments], env=environment, capture_output=True, text=True, timeout=60)
    print(f"$ {Path(program).name} {' '.join(arguments)}\n{result.stdout}{result.stderr}exit status: {result.returncode}\n", flush=True)
    if check and result.returncode != 0:
        raise SystemExit(f"{program} {arguments} failed")
    return result


def herdr(environment, *arguments, check=True):
    return run(environment, "herdr", *arguments, check=check)


def result(environment, *arguments):
    return json.loads(herdr(environment, *arguments).stdout)["result"]


def wait_for(predicate, seconds):
    deadline = time.monotonic() + seconds
    while time.monotonic() < deadline:
        if predicate():
            return True
        time.sleep(0.3)
    return False


def agents(environment):
    return result(environment, "agent", "list")["agents"]


def focused(environment):
    workspace = next(w for w in result(environment, "workspace", "list")["workspaces"] if w["focused"])
    panes = result(environment, "pane", "list", "--workspace", workspace["workspace_id"])["panes"]
    return next(p["pane_id"] for p in panes if p["focused"])


def focus_elsewhere(environment, directory):
    herdr(environment, "workspace", "create", "--cwd", str(directory), "--label", "elsewhere", "--focus")


def jump_resumes(environment, daglite, issue, worktree, log, resumes_before):
    run(environment, daglite, "jump", issue)
    resumed = wait_for(lambda: log.read_text().count("--resume fake-session-1") > resumes_before, 20)
    agent = next((a for a in agents(environment) if a.get("cwd") == worktree), None)
    print("agent after jump:", json.dumps(agent))
    return resumed and agent is not None and focused(environment) == agent["pane_id"]


def experiment(directory, environment, daglite):
    log = directory / "claude.log"
    log.touch()
    (directory / "bin").mkdir()
    shutil.copy(Path(shutil.which("bash")).resolve(), directory / "bin/claude")
    (directory / "fake.sh").write_text(FAKE_AGENT)
    (directory / ".profile").write_text(
        f"export PATH='{environment['PATH']}'\nclaude() {{ {directory}/bin/claude {directory}/fake.sh {log} \"$@\"; }}\n"
    )
    repo = directory / "repo"
    subprocess.run(["git", "init", "-q", "-b", "main", str(repo)], check=True)
    subprocess.run(["git", "-C", str(repo), "-c", "user.name=t", "-c", "user.email=t@t", "commit", "-q", "--allow-empty", "-m", "init"], check=True)
    results = {}
    server = subprocess.Popen(["herdr", "server"], env=environment, cwd=directory, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    try:
        wait_for(lambda: "running" in herdr(environment, "status", "server", check=False).stdout, 15)
        created = result(environment, "worktree", "create", "--cwd", str(repo), "--branch", "feat", "--no-focus", "--trust-repository")
        worktree = created["worktree"]["path"]
        workspace = created["workspace"]["workspace_id"]
        repo_key = subprocess.run(["git", "-C", str(repo), "rev-parse", "--path-format=absolute", "--git-common-dir"], capture_output=True, text=True, check=True).stdout.strip()
        issue = run(environment, daglite, "issue", "add", "--title", "resume me", "--check", "resumes", "--worktree-path", worktree, "--repository", repo_key, "--branch", "feat", "--workspace", workspace).stdout.strip()
        first = result(environment, "agent", "start", "feat", "--kind", "claude", "--pane", created["root_pane"]["pane_id"])["agent"]["pane_id"]
        run(environment, daglite, "session", "attach", "--issue", issue, "--harness", "claude", "--session-id", "fake-session-1")

        focus_elsewhere(environment, directory)
        run(environment, daglite, "jump", issue)
        results["live agent is focused"] = focused(environment) == first and log.read_text().count("--resume") == 0

        herdr(environment, "pane", "split", first, "--direction", "right", "--no-focus")
        herdr(environment, "pane", "close", first)
        wait_for(lambda: not any(a.get("cwd") == worktree for a in agents(environment)), 10)
        focus_elsewhere(environment, directory)
        results["closed pane, open workspace: resumed and focused"] = jump_resumes(environment, daglite, issue, worktree, log, 0)

        herdr(environment, "workspace", "close", workspace)
        for parent in result(environment, "workspace", "list")["workspaces"]:
            if (parent.get("worktree") or {}).get("checkout_path") == str(repo):
                herdr(environment, "workspace", "close", parent["workspace_id"])
        wait_for(lambda: not any(a.get("cwd") == worktree for a in agents(environment)), 10)
        focus_elsewhere(environment, directory)
        results["closed workspace: reopened, resumed and focused"] = jump_resumes(environment, daglite, issue, worktree, log, 1)

        run(environment, daglite, "session", "attach", "--issue", issue, "--harness", "pi", "--session-id", "pi-1")
        shell = None
        for agent in agents(environment):
            shell = result(environment, "pane", "split", agent["pane_id"], "--direction", "right", "--no-focus")["pane"]
            herdr(environment, "pane", "close", agent["pane_id"])
        focus_elsewhere(environment, directory)
        run(environment, daglite, "jump", issue)
        results["pi session, open workspace: workspace is focused"] = shell is not None and focused(environment) == shell["pane_id"]

        herdr(environment, "workspace", "close", shell["workspace_id"])
        refused = run(environment, daglite, "jump", issue, check=False)
        results["pi session is refused with its reason"] = refused.returncode != 0 and "only claude is supported" in refused.stderr
    finally:
        herdr(environment, "server", "stop", check=False)
        server.wait(timeout=20)
    print(f"--- {log.name}\n{log.read_text()}")
    print("RESULT:", json.dumps(results, indent=1))
    return all(results.values())


def main():
    daglite = str(Path(sys.argv[1]).resolve())
    directory = Path(tempfile.mkdtemp(prefix="hj-", dir="/private/tmp"))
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
        ok = experiment(directory, environment, daglite)
    finally:
        shutil.rmtree(directory)
    raise SystemExit(0 if ok else 1)


if __name__ == "__main__":
    main()
