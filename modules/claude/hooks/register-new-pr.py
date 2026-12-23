#!/usr/bin/env python3
import json
import os
import re
import shutil
import subprocess
import sys

from shell_text import commands_and_comments, shell_tokens

STATE_CHANGING_PR_ACTIONS = ("create", "merge", "close", "ready")
STATE_READING_PR_ACTIONS = ("view", "status", "checks", "list")
PR_ACTIONS = STATE_CHANGING_PR_ACTIONS + STATE_READING_PR_ACTIONS
PR_ACTION_FALLBACK = re.compile(r"\b(?:fj|gh)\b[^;&|\n]*\bpr\s+(" + "|".join(PR_ACTIONS) + r")\b")
QUOTES = re.compile(r"['\"]")
BROWSER_FLAGS = {"--web", "-w"}


def pr_action(command):
    try:
        commands, _ = commands_and_comments(shell_tokens(command))
    except (ValueError, IndexError):
        match = PR_ACTION_FALLBACK.search(command)
        return match.group(1) if match else None
    for command_tokens in commands:
        words = [QUOTES.sub("", token) for token, _, _ in command_tokens]
        if os.path.basename(words[0]) not in ("fj", "gh") or BROWSER_FLAGS.intersection(words):
            continue
        for i in range(1, len(words) - 1):
            if words[i] == "pr" and words[i + 1] in PR_ACTIONS:
                return words[i + 1]
    return None


def main():
    payload = json.load(sys.stdin)
    action = pr_action(payload["tool_input"]["command"]) if payload["tool_name"] == "Bash" else None
    if action is None:
        return 0
    if os.environ.get("HERDR_ENV") != "1" or not shutil.which("herdr-contents"):
        return 0
    sync = subprocess.run(
        ["herdr-contents", "sync", *(["--force"] if action in STATE_CHANGING_PR_ACTIONS else []), "--json", "--cwd", payload["cwd"]],
        capture_output=True,
        text=True,
        timeout=20,
    )
    if action != "create" or (sync.returncode == 0 and json.loads(sync.stdout).get("changed")):
        return 0
    print(
        "register-new-pr: herdr-contents sync found no PR for this branch "
        f"(exit {sync.returncode}: {sync.stderr.strip() or sync.stdout.strip()}). "
        'If the PR exists, register it: herdr-contents add <pr-url> --kind pr --title "<title>"',
        file=sys.stderr,
    )
    return 2


if __name__ == "__main__":
    sys.exit(main())
