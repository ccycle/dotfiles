#!/usr/bin/env python3
import json
import os
import re
import shlex
import subprocess
import sys

SAME_COMMAND = r"[^;&|\n]*"
DISCARDS_WORKTREE = re.compile(
    rf"\bgit\b{SAME_COMMAND}\breset\b{SAME_COMMAND}\s--hard\b"
    rf"|\bgit\b{SAME_COMMAND}\b(?:checkout|restore)\b{SAME_COMMAND}\s\.(?=\s|$|[;&|])"
)


def target_dir_for_match(match_text, cwd):
    try:
        tokens = shlex.split(match_text)
    except ValueError:
        tokens = match_text.split()
    target = cwd
    i = 1
    while i < len(tokens):
        tok = tokens[i]
        if tok in ("reset", "checkout", "restore"):
            break
        if tok == "-C" and i + 1 < len(tokens):
            target = os.path.join(target, tokens[i + 1])
            i += 2
            continue
        if tok.startswith("-C") and len(tok) > 2:
            target = os.path.join(target, tok[2:])
            i += 1
            continue
        i += 1
    return target


def has_uncommitted_changes(cwd):
    if not os.path.isdir(cwd):
        return False
    status = subprocess.run(
        ["git", "status", "--porcelain"], cwd=cwd, capture_output=True, text=True
    )
    return status.returncode == 0 and status.stdout != ""


def main():
    payload = json.load(sys.stdin)
    if payload["tool_name"] != "Bash":
        return
    command = payload["tool_input"]["command"]
    cwd = payload["cwd"]
    matches = list(DISCARDS_WORKTREE.finditer(command))
    if not any(has_uncommitted_changes(target_dir_for_match(m.group(0), cwd)) for m in matches):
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
