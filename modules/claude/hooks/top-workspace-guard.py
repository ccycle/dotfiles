#!/usr/bin/env python3
import json
import os
import re
import shlex
import subprocess
import sys

TOP_LABEL = "top"
EDIT_TOOLS = {"Edit": "file_path", "Write": "file_path", "NotebookEdit": "notebook_path"}
SAFE_WRITE_ROOTS = (
    "/tmp", "/private/tmp", "/var/folders", "/private/var/folders", "/dev/null", "/dev/stdout", "/dev/stderr",
)
SEPARATOR_CHARS = set(";&|\n()")
REDIRECT_CHARS = set("<>&|")
DESTINATION_LAST = {"cp", "install", "rsync", "ln"}
WRAPPERS = {"sudo", "env", "command", "exec", "nohup", "time", "nice", "xargs", "builtin"}
SHELLS = {"bash", "sh", "zsh"}
FILE_MUTATORS = {
    "tee", "cp", "mv", "rm", "touch", "mkdir", "rmdir", "ln", "install",
    "truncate", "patch", "chmod", "chown", "rsync",
}
WORKTREE_MUTATING_GIT = {
    "add", "apply", "am", "checkout", "cherry-pick", "clean", "commit", "merge", "mv",
    "pull", "rebase", "reset", "restore", "revert", "rm", "stash", "switch",
}
GIT_OPTIONS_WITH_VALUE = {"-C", "-c", "--git-dir", "--work-tree", "--namespace"}
HEREDOC = re.compile(r"(<<-?\s*(['\"]?)(\w+)\2[^\n]*)\n.*?\n[ \t]*\3[ \t]*(?=\n|$)", re.S)
IN_PLACE_FLAG = re.compile(r"^-[A-Za-z]*i|^--in-place")
ASSIGNMENT = re.compile(r"^[A-Za-z_]\w*=")

DENY_REASON = (
    "This session runs in the herdr top workspace, which only dispatches work: it must not change "
    "files outside a temporary directory. Hand the change to its own herdr worktree with the "
    "/herdr-worktree skill. Write dispatch prompt files under an absolute /tmp path."
)


def is_temp_path(path, cwd):
    absolute = os.path.normpath(os.path.join(cwd, path))
    return ".." not in path.split("/") and any(
        absolute == root or absolute.startswith(root + "/") for root in SAFE_WRITE_ROOTS
    )


def tokenize(command):
    lexer = shlex.shlex(command, posix=True, punctuation_chars=";&|\n<>()")
    lexer.whitespace = " \t\r"
    lexer.commenters = ""
    lexer.whitespace_split = True
    return list(lexer)


def split_segments(tokens):
    segments, current = [], []
    for token in tokens:
        if set(token) <= SEPARATOR_CHARS:
            segments.append(current)
            current = []
        else:
            current.append(token)
    segments.append(current)
    return [segment for segment in segments if segment]


def writes_outside_temp(segment, cwd):
    args = []
    skip_next = False
    for index, token in enumerate(segment):
        if skip_next:
            skip_next = False
            continue
        if set(token) <= REDIRECT_CHARS and ">" in token:
            target = segment[index + 1] if index + 1 < len(segment) else ""
            skip_next = True
            if not (re.fullmatch(r"\d+|-", target) or is_temp_path(target, cwd)):
                return True
        elif set(token) <= REDIRECT_CHARS and "<" in token:
            skip_next = True
        else:
            args.append(token)
    return args_write_outside_temp(args, cwd)


def args_write_outside_temp(args, cwd):
    while args and (ASSIGNMENT.match(args[0]) or args[0] in WRAPPERS):
        wrapper = args.pop(0)
        while wrapper in WRAPPERS and args and args[0].startswith("-"):
            args.pop(0)
    if not args:
        return False
    program, rest = os.path.basename(args[0]), args[1:]
    operands = [arg for arg in rest if not arg.startswith("-")]
    if program in SHELLS and "-c" in rest:
        script = rest[rest.index("-c") + 1 :][:1]
        return not script or command_writes_outside_temp(script[0], cwd)
    if program in FILE_MUTATORS:
        written = operands[-1:] if program in DESTINATION_LAST else operands
        return not written or not all(is_temp_path(arg, cwd) for arg in written)
    if program in {"sed", "perl"}:
        return any(IN_PLACE_FLAG.match(arg) for arg in rest if arg.startswith("-"))
    if program == "git":
        return git_subcommand(rest) in WORKTREE_MUTATING_GIT
    return False


def git_subcommand(args):
    index = 0
    while index < len(args) and args[index].startswith("-"):
        index += 2 if args[index] in GIT_OPTIONS_WITH_VALUE else 1
    return args[index] if index < len(args) else None


def command_writes_outside_temp(command, cwd):
    tokens = tokenize(HEREDOC.sub(r"\1", command))
    return any(writes_outside_temp(segment, cwd) for segment in split_segments(tokens))


def changes_files(payload):
    tool, tool_input, cwd = payload["tool_name"], payload["tool_input"], payload["cwd"]
    if tool in EDIT_TOOLS:
        return not is_temp_path(tool_input[EDIT_TOOLS[tool]], cwd)
    if tool != "Bash":
        return False
    try:
        return command_writes_outside_temp(tool_input["command"], cwd)
    except ValueError:
        return True


def in_top_workspace():
    if os.environ.get("HERDR_ENV") != "1":
        return False
    workspace = subprocess.run(
        ["herdr", "workspace", "get", os.environ["HERDR_WORKSPACE_ID"]],
        capture_output=True,
        text=True,
        check=True,
    )
    return json.loads(workspace.stdout)["result"]["workspace"]["label"] == TOP_LABEL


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
    if not changes_files(payload):
        return
    try:
        top = in_top_workspace()
    except (KeyError, ValueError, OSError, subprocess.CalledProcessError) as error:
        deny(
            "Could not tell whether this session runs in the herdr top workspace "
            f"({type(error).__name__}: {error}); file changes are refused until it can."
        )
        return
    if top:
        deny(DENY_REASON)


if __name__ == "__main__":
    main()
