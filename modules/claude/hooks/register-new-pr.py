#!/usr/bin/env python3
import json
import os
import re
import shutil
import subprocess
import sys

from pr_command import REMOTE_URL, STATE_CHANGING_PR_ACTIONS, pr_action

GH_PR_URL = re.compile(r"https://github\.com/[\w.-]+/[\w.-]+/pull/\d+")
FJ_CREATED = re.compile(r"created pull request #\u2068?(\d+)\u2069?: \u2068?([^\u2069\n]*)")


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
