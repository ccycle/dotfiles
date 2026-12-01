#!/usr/bin/env python3
import json
import re
import subprocess
import sys

SAME_COMMAND = r"[^;&|\n]*"
DISCARDS_WORKTREE = re.compile(
    rf"\bgit\b{SAME_COMMAND}\breset\b{SAME_COMMAND}\s--hard\b"
    rf"|\bgit\b{SAME_COMMAND}\b(?:checkout|restore)\b{SAME_COMMAND}\s\.(?=\s|$|[;&|])"
)


def has_uncommitted_changes(cwd):
    status = subprocess.run(
        ["git", "status", "--porcelain"], cwd=cwd, capture_output=True, text=True
    )
    return status.returncode == 0 and status.stdout != ""


def main():
    payload = json.load(sys.stdin)
    if payload["tool_name"] != "Bash":
        return
    command = payload["tool_input"]["command"]
    if not DISCARDS_WORKTREE.search(command) or not has_uncommitted_changes(payload["cwd"]):
        return
    json.dump(
        {
            "hookSpecificOutput": {
                "hookEventName": "PreToolUse",
                "permissionDecision": "deny",
                "permissionDecisionReason": (
                    "This command discards worktree changes (git reset --hard / checkout . / restore .) "
                    "while `git status --porcelain` is non-empty, and an earlier step in a chain may fail "
                    "and leave edits behind. Run it as its own command after you commit, or after "
                    "`git stash push -u -m <unique-tag>`."
                ),
            }
        },
        sys.stdout,
    )


if __name__ == "__main__":
    main()
