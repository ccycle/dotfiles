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
NO_EFFECT_FLAGS = {"--web", "-w", "--help", "-h"}
GH_PR_URL = re.compile(r"https://github\.com/[\w.-]+/[\w.-]+/pull/\d+")
FJ_CREATED = re.compile(r"created pull request #\u2068?(\d+)\u2069?: \u2068?([^\u2069\n]*)")
REMOTE_URL = re.compile(r"(?:\w+://)?(?:[^@/]*@)?([^/:]+)(?::\d+/|[:/])(.+?)(?:\.git)?/?")


def pr_action(command):
    try:
        commands, _ = commands_and_comments(shell_tokens(command))
    except (ValueError, IndexError):
        match = PR_ACTION_FALLBACK.search(command)
        return match.groups() if match else None
    found = None
    for command_tokens in commands:
        words = [QUOTES.sub("", token) for token, _, _ in command_tokens]
        tool = os.path.basename(words[0])
        if tool not in ("fj", "gh") or NO_EFFECT_FLAGS.intersection(words):
            continue
        for i in range(1, len(words) - 1):
            if words[i] == "pr" and words[i + 1] in PR_ACTIONS:
                if words[i + 1] == "create":
                    return tool, "create"
                found = found or (tool, words[i + 1])
    return found


def created_prs(tool, stdout, cwd):
    if tool == "gh":
        return [(url, None) for url in GH_PR_URL.findall(stdout)]
    created = FJ_CREATED.findall(stdout)
    if not created:
        return []
    remote = subprocess.run(
        ["git", "-C", cwd, "remote", "get-url", "origin"], capture_output=True, text=True, timeout=5
    )
    match = REMOTE_URL.fullmatch(remote.stdout.strip())
    if not match:
        return []
    host, repo = match.groups()
    return [(f"https://{host}/{repo}/pulls/{number}", title) for number, title in created]


def register(tool, payload):
    prs = created_prs(tool, payload["tool_response"]["stdout"], payload["cwd"])
    errors = [] if prs else ["could not read the new PR from the command output and origin remote"]
    for url, title in prs:
        add = subprocess.run(
            [
                "herdr-attachments", "add", url, "--kind", "pr",
                *(["--title", title] if title else []),
                "--added-by", "register-new-pr", "--cwd", payload["cwd"],
            ],
            capture_output=True,
            text=True,
            timeout=20,
        )
        if add.returncode != 0:
            errors.append(f"herdr-attachments add {url} failed: {add.stderr.strip()}")
    if not errors:
        return 0
    print(
        f"register-new-pr: {'; '.join(errors)}. "
        'If the PR exists, register it: herdr-attachments add <pr-url> --kind pr --title "<title>"',
        file=sys.stderr,
    )
    return 2


def main():
    payload = json.load(sys.stdin)
    found = pr_action(payload["tool_input"]["command"]) if payload["tool_name"] == "Bash" else None
    if found is None:
        return 0
    if os.environ.get("HERDR_ENV") != "1" or not shutil.which("herdr-attachments"):
        return 0
    tool, action = found
    if action == "create":
        return register(tool, payload)
    subprocess.run(
        ["herdr-attachments", "sync", *(["--force"] if action in STATE_CHANGING_PR_ACTIONS else []), "--cwd", payload["cwd"]],
        capture_output=True,
        timeout=20,
    )
    return 0


if __name__ == "__main__":
    sys.exit(main())
