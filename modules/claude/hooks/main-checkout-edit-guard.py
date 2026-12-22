#!/usr/bin/env python3
import json
import os
import subprocess
import sys

EDIT_TOOLS = {"Edit": "file_path", "Write": "file_path", "NotebookEdit": "notebook_path"}
DEPLOYED_SKILL_DIRS = (".claude/skills", ".agents/skills", ".gemini/config/skills")


def checkout(path):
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
        return None, False
    toplevel, git_dir, common_dir = probe.stdout.splitlines()
    return os.path.realpath(toplevel), os.path.realpath(git_dir) == os.path.realpath(common_dir)


def main_worktree_root(path):
    toplevel, is_main = checkout(path)
    return toplevel if is_main else None


def nearest_existing_dir(path):
    path = os.path.dirname(os.path.abspath(path))
    while not os.path.isdir(path):
        path = os.path.dirname(path)
    return path


def is_deployed_skill_path(path):
    return any(path.startswith(os.path.expanduser(f"~/{d}/")) for d in DEPLOYED_SKILL_DIRS)


def deny(reason):
    json.dump(
        {
            "hookSpecificOutput": {
                "hookEventName": "PreToolUse",
                "permissionDecision": "deny",
                "permissionDecisionReason": reason,
            }
        },
        sys.stdout,
    )


def main():
    payload = json.load(sys.stdin)
    path_key = EDIT_TOOLS.get(payload["tool_name"])
    if path_key is None:
        return
    cwd = payload["cwd"]
    target = os.path.normpath(os.path.join(cwd, payload["tool_input"][path_key]))
    root, is_main = checkout(cwd)
    if root is None:
        return
    if not is_main and is_deployed_skill_path(target) and os.path.isdir(os.path.join(root, "modules/agents/skills")):
        deny(
            f"{target} is a deployed skill path outside this worktree: it resolves into the main checkout "
            f"or creates a stray directory. Write the worktree copy instead: {root}/modules/agents/skills/<name>/... "
            f"(global skill) or {root}/.agents/skills/<name>/... (repo-scoped skill)."
        )
        return
    if not is_main or os.environ.get("HERDR_ENV") != "1":
        return
    if main_worktree_root(nearest_existing_dir(target)) != root:
        return
    deny(
        "This session runs in the main checkout, which stays a dispatcher inside Herdr: "
        "it must not edit files there. Hand the implementation to a herdr worktree with "
        "the /herdr-worktree skill, or continue from a herdr worktree session."
    )


if __name__ == "__main__":
    main()
