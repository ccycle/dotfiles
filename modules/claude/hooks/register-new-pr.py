#!/usr/bin/env python3
import json
import os
import re
import shutil
import subprocess
import sys

from shell_text import commands_and_comments, shell_tokens

PR_CREATE_FALLBACK = re.compile(r"\b(?:fj|gh)\b[^;&|\n]*\bpr\s+create\b")
QUOTES = re.compile(r"['\"]")
BROWSER_FLAGS = {"--web", "-w"}


def creates_pr(command):
    try:
        commands, _ = commands_and_comments(shell_tokens(command))
    except (ValueError, IndexError):
        return bool(PR_CREATE_FALLBACK.search(command))
    for command_tokens in commands:
        words = [QUOTES.sub("", token) for token, _, _ in command_tokens]
        if os.path.basename(words[0]) not in ("fj", "gh") or BROWSER_FLAGS.intersection(words):
            continue
        if any(words[i : i + 2] == ["pr", "create"] for i in range(1, len(words) - 1)):
            return True
    return False


def main():
    payload = json.load(sys.stdin)
    if payload["tool_name"] != "Bash" or not creates_pr(payload["tool_input"]["command"]):
        return 0
    if os.environ.get("HERDR_ENV") != "1" or not shutil.which("herdr-contents"):
        return 0
    sync = subprocess.run(
        ["herdr-contents", "sync", "--force", "--json", "--cwd", payload["cwd"]],
        capture_output=True,
        text=True,
        timeout=20,
    )
    if sync.returncode == 0 and json.loads(sync.stdout).get("changed"):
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
