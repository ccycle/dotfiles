#!/usr/bin/env python3
import json
import os
import shutil
import subprocess
import sys
import tempfile
import time
from pathlib import Path

CONTENTS_DIR = Path(__file__).resolve().parents[2]
PR_URL = "https://forgejo.example.internal/o/r/pulls/7"
SUBTAB_URL = PR_URL + "/files#diff-1"

FAKE_AGENT = r"""
received=$1
printf '\033[2J\033[H❯ '
while IFS= read -r line; do
  printf '%s\n' "$line" >> "$received"
  printf '\033[2J\033[H✳ Thinking…'
  /bin/sleep 3
  printf '\033[2J\033[Hanswer to: %s\n❯ ' "$line"
done
"""


def run(environment, *arguments, stdin=None):
    result = subprocess.run(list(arguments), env=environment, capture_output=True, text=True, timeout=90, input=stdin)
    print(f"$ {' '.join(arguments)}\n{result.stdout}{result.stderr}exit status: {result.returncode}\n")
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


def ssh_like(environment, binary, command, stdin):
    keep = {k: environment[k] for k in ("HERDR_SESSION", "HERDR_ATTACHMENTS_STATE_DIR", "HERDR_PLUGIN_CONFIG_DIR", "XDG_CONFIG_HOME")}
    env_args = [f"{k}={v}" for k, v in keep.items()]
    return run(
        {},
        "/usr/bin/env", "-i", f"HOME={os.environ['HOME']}", f"USER={os.environ['USER']}", f"LOGNAME={os.environ['USER']}",
        "SHELL=/bin/zsh", "PATH=/usr/bin:/bin:/usr/sbin:/sbin", *env_args,
        "/bin/zsh", "-c", f"export XDG_CONFIG_HOME={keep['XDG_CONFIG_HOME']}; echo herdr=$(command -v herdr); {binary} {command}",
        stdin=stdin,
    )


def experiment(directory, environment, binary):
    bash = Path(shutil.which("bash")).resolve()
    (directory / "bin").mkdir()
    shutil.copy(bash, directory / "bin/claude")
    (directory / "fake.sh").write_text(FAKE_AGENT)
    received = directory / "received.txt"
    received.touch()
    repo, worktree = directory / "repo", directory / "reply-probe"
    git = ["git", "-c", "user.name=t", "-c", "user.email=t@t"]
    subprocess.run([*git, "init", "-q", "-b", "main", str(repo)], check=True)
    subprocess.run([*git, "-C", str(repo), "commit", "-q", "--allow-empty", "-m", "i"], check=True)
    subprocess.run([*git, "-C", str(repo), "worktree", "add", "-q", "-b", "reply-probe", str(worktree)], check=True)

    server = subprocess.Popen(["herdr", "server"], env=environment, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    try:
        wait_for(lambda: subprocess.run(["herdr", "workspace", "list"], env=environment, capture_output=True).returncode == 0, 10)
        run(environment, "herdr", "worktree", "open", "--cwd", str(repo), "--path", str(worktree), "--label", "reply-probe", "--no-focus", "--trust-repository")
        panes = json.loads(run(environment, "herdr", "pane", "list").stdout)["result"]["panes"]
        pane = next(p["pane_id"] for p in panes if Path(p["cwd"]).resolve() == worktree)
        run(environment, "herdr", "pane", "run", pane, f"cd {worktree} && {directory}/bin/claude {directory}/fake.sh {received}")
        if not wait_for(lambda: status(environment, pane) == "idle", 20):
            print(f"agent never became idle; status {status(environment, pane)}")
            return False
        run(environment, binary, "add", "--cwd", str(worktree), PR_URL, "--kind", "pr", "--title", "probe PR")

        sent = ssh_like(environment, binary, f"reply '{SUBTAB_URL}'", "hello from ios\n")
        got = wait_for(lambda: "hello from ios" in received.read_text(), 5)
        wait_for(lambda: status(environment, pane) == "working", 5)
        busy = ssh_like(environment, binary, f"reply '{SUBTAB_URL}'", "second\n")
        wait_for(lambda: status(environment, pane) in ("idle", "done"), 15)
        waited = ssh_like(environment, binary, f"reply --wait 20 '{SUBTAB_URL}'", "with wait\n")

        checks = {
            "reply exit 0 and confirmation": sent.returncode == 0 and "in reply-probe (branch reply-probe, open)" in sent.stdout,
            "text reached the agent": got,
            "busy agent refused": busy.returncode != 0 and "is working" in busy.stderr and "second" not in received.read_text(),
            "--wait printed the answer": waited.returncode == 0 and "answer to: with wait" in waited.stdout,
        }
        for name, ok in checks.items():
            print(f"RESULT {'ok  ' if ok else 'FAIL'} {name}")
        return all(checks.values())
    finally:
        subprocess.run(["herdr", "server", "stop"], env=environment, capture_output=True)
        server.wait(timeout=10)


def main():
    binary = sys.argv[1] if len(sys.argv) > 1 else str(CONTENTS_DIR / "target/debug/herdr-attachments")
    directory = Path(tempfile.mkdtemp(prefix="rl-", dir="/private/tmp")).resolve()
    config_dir = directory / "plugin-config"
    config_dir.mkdir()
    (config_dir / "config.toml").write_text(
        '[sync]\non_focus = false\nttl_seconds = 300\nshow_progress = false\n\n[picker]\ndefault_mode = "current"\n\n[forges."github.com"]\ncli = "gh"\n'
    )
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
        "HERDR_ATTACHMENTS_STATE_DIR": str(directory / "attachments"),
        "HERDR_PLUGIN_CONFIG_DIR": str(config_dir),
    }
    (directory / ".profile").write_text(f"export PATH='{os.environ['PATH']}'\n")
    try:
        ok = experiment(directory, environment, binary)
    finally:
        shutil.rmtree(directory)
    raise SystemExit(0 if ok else 1)


if __name__ == "__main__":
    main()
