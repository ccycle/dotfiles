#!/usr/bin/env python3
import json
import os
import re
import subprocess
import sys
from urllib.parse import quote

from pr_command import PR_ACTION_FALLBACK, REMOTE_URL, command_words, pr_invocation
from shell_text import without_data_heredocs

NEXT_STEP = (
    "One worktree carries one PR, in any state (open, merged, or closed). Push follow-up commits to that PR "
    "if it is still open; otherwise dispatch the work to a new worktree with the /herdr-worktree skill."
)
UNRESOLVED = re.compile(r"[$`]")
SWITCHED = re.compile(r"checkout: moving from (\S+) to \S+")
COMMITTED = ("commit", "cherry-pick")
DETACHED = re.compile(r"[0-9a-f]{40}|HEAD")


class Refused(Exception):
    pass


def run(args, cwd):
    result = subprocess.run(args, cwd=cwd, capture_output=True, text=True, timeout=8)
    if result.returncode != 0:
        raise Refused(f"Could not check for an existing PR: `{' '.join(args)}` failed: {result.stderr.strip()}")
    return result.stdout.strip()


def option(words, *names):
    for i, word in enumerate(words):
        name, joined, value = word.partition("=")
        if name in names:
            if not joined:
                value = words[i + 1] if i + 1 < len(words) else ""
            if not value or UNRESOLVED.search(value):
                raise Refused(f"Write the value of {name} literally so the PR guard can check it.")
            return value
    return None


def committed_branches(cwd, current):
    git_dir, common_dir = run(
        ["git", "rev-parse", "--path-format=absolute", "--absolute-git-dir", "--git-common-dir"], cwd
    ).splitlines()
    if os.path.realpath(git_dir) == os.path.realpath(common_dir):
        return []
    branch, found = current, []
    for subject in run(["git", "log", "-g", "--format=%gs", "HEAD", "--"], cwd).splitlines():
        switched = SWITCHED.fullmatch(subject)
        if switched:
            branch = switched.group(1)
        elif subject.startswith(COMMITTED) and not DETACHED.fullmatch(branch):
            found.append(branch)
    return found


def literal_repo(tool, words):
    try:
        return option(words, "--repo", "-R" if tool == "gh" else "-r")
    except Refused:
        return None


def repositories(tool, words, cwd):
    remotes = []
    for name in run(["git", "remote"], cwd).splitlines():
        match = REMOTE_URL.fullmatch(run(["git", "remote", "get-url", name], cwd))
        if match and (match.group(1) == "github.com") == (tool == "gh"):
            remotes.append(match.groups())
    if not remotes:
        raise Refused(f"Could not check for an existing PR: {cwd} has no git remote that `{tool}` serves.")
    named = literal_repo(tool, words)
    if named:
        return [(remotes[0][0], "/".join(named.split("/")[-2:]))]
    return list(dict.fromkeys(remotes))


def existing_pr(tool, host, repo, branch, cwd):
    if tool == "gh":
        found = json.loads(run(
            ["gh", "pr", "list", "--repo", f"{host}/{repo}", "--head", branch, "--state", "all", "--json", "url"], cwd
        ))
        return found[0]["url"] if found else None
    url = f"https://{host}/api/v1/repos/{repo}/pulls?state=all&limit=50&head={quote(branch, safe='')}"
    found = json.loads(run(["curl", "-fsS", "--max-time", "5", url], cwd))
    return next((pr["html_url"] for pr in found if pr["head"]["label"] == branch), None)


def check(tool, words, cwd):
    head = option(words, "--head", *(["-H"] if tool == "gh" else []))
    current = run(["git", "rev-parse", "--abbrev-ref", "HEAD"], cwd)
    branches = [head.split(":")[-1] if head else current, *committed_branches(cwd, current)]
    targets = repositories(tool, words, cwd)
    for branch in dict.fromkeys(branches):
        for host, repo in targets:
            url = existing_pr(tool, host, repo, branch, cwd)
            if url:
                raise Refused(f"Branch {branch} of this worktree already has a PR: {url}. {NEXT_STEP}")


def check_command(command, cwd):
    text = without_data_heredocs(command)
    try:
        commands = command_words(text)
    except (ValueError, IndexError):
        match = PR_ACTION_FALLBACK.search(text)
        if match and match.group(1) == "create":
            raise Refused("Could not parse this command to check for an existing PR; pass the body with --body-file.")
        return
    for words in commands:
        if words[0] in ("cd", "pushd") and len(words) > 1:
            cwd = os.path.join(cwd, os.path.expanduser(words[1]))
            continue
        invocation = pr_invocation(words)
        if invocation and invocation[1] == "create" and not {"--help", "-h"}.intersection(words):
            tool = invocation[0]
            directory = option(words, "--cwd", "-C") if tool == "fj" else None
            check(tool, words, os.path.join(cwd, directory) if directory else cwd)


def main():
    payload = json.load(sys.stdin)
    if payload["tool_name"] != "Bash":
        return
    try:
        check_command(payload["tool_input"]["command"], payload["cwd"])
    except (Refused, OSError, subprocess.TimeoutExpired, ValueError, KeyError) as error:
        reason = str(error) if isinstance(error, Refused) else (
            f"Could not check for an existing PR ({type(error).__name__}: {error})."
        )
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


if __name__ == "__main__":
    main()
