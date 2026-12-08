#!/usr/bin/env python3
import json
import os
import subprocess
import sys

EDIT_TOOLS = {"Edit": "file_path", "Write": "file_path", "NotebookEdit": "notebook_path"}


def main_worktree_root(path):
    probe = subprocess.run(
        [
            "git",
            "-C",
            path,
            "rev-parse",
            "--path-format=absolute",
            "--show-toplevel",
            "--absolute-git-dir",
            "--git-common-dir",
        ],
        capture_output=True,
        text=True,
    )
    if probe.returncode != 0:
        return None
    toplevel, git_dir, common_dir = probe.stdout.splitlines()
    return os.path.realpath(toplevel) if os.path.realpath(git_dir) == os.path.realpath(common_dir) else None


def nearest_existing_dir(path):
    path = os.path.dirname(os.path.abspath(path))
    while not os.path.isdir(path):
        path = os.path.dirname(path)
    return path


def main():
    payload = json.load(sys.stdin)
    path_key = EDIT_TOOLS.get(payload["tool_name"])
    if path_key is None or os.environ.get("HERDR_ENV") != "1":
        return
    cwd = payload["cwd"]
    session_root = main_worktree_root(cwd)
    if session_root is None:
        return
    target = os.path.join(cwd, payload["tool_input"][path_key])
    if main_worktree_root(nearest_existing_dir(target)) != session_root:
        return
    json.dump(
        {
            "hookSpecificOutput": {
                "hookEventName": "PreToolUse",
                "permissionDecision": "deny",
                "permissionDecisionReason": (
                    "This session runs in the main checkout, which stays a dispatcher inside Herdr: "
                    "it must not edit files there. Hand the implementation to a herdr worktree with "
                    "the /herdr-worktree skill, or continue from a herdr worktree session."
                ),
            }
        },
        sys.stdout,
    )


if __name__ == "__main__":
    main()
