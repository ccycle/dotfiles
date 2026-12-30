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
HOME_PREFIX = re.compile(r"^(~|\$HOME|\$\{HOME\})(?=/|$)")
EXPANSION = re.compile(r"[$`]")
SCRIPT_FLAG = re.compile(r"^-[^-i]*[eEf]$|^--(expression|file)$")
ATTACHED_SCRIPT_FLAG = re.compile(r"^-[^-i]*[eEf].|^--(expression|file)=")
UNKNOWN_DIR = "/unknown-directory"

DENY_REASON = (
    "This session runs in the herdr top workspace, which only dispatches work: it must not change "
    "files outside a temporary directory. Hand the change to its own herdr worktree with the "
    "/herdr-worktree skill. Write dispatch prompt files under an absolute /tmp path. "
    "For a change the user already approved that cannot go to a worktree (deleting a state file, a sudo "
    "command), prepare the command with the /herdr-tab-handoff skill instead of suggesting `!`."
)


def expand_home(path):
    return HOME_PREFIX.sub(lambda _: os.environ["HOME"], path)


def is_safe_path(path, cwd):
    path = expand_home(path)
    if ".." in path.split("/") or EXPANSION.match(path):
        return False
    absolute = os.path.normpath(os.path.join(cwd, path))
    memory = re.escape(os.environ["HOME"]) + r"/\.claude/projects/[^/]+/memory(/|$)"
    return bool(re.match(memory, absolute)) or any(
        absolute == root or absolute.startswith(root + "/") for root in SAFE_WRITE_ROOTS
    )


def tokenize(command):
    lexer = shlex.shlex(command, posix=True, punctuation_chars=";&|\n<>()")
    lexer.whitespace = " \t\r"
    lexer.commenters = ""
    lexer.whitespace_split = True
    return list(lexer)


def split_segments(tokens):
    segments, separator, current = [], "", []
    for token in tokens:
        if token and set(token) <= SEPARATOR_CHARS:
            if current:
                segments.append((separator, current))
                separator, current = "", []
            separator += token.replace("\n", "") or ";"
        else:
            current.append(token)
    segments.append((separator, current))
    return segments


def cd_target(args, cwd):
    operands = [expand_home(arg) for arg in args if not arg.startswith("-")]
    if len(operands) != 1 or EXPANSION.search(operands[0]) or ".." in operands[0].split("/"):
        return UNKNOWN_DIR
    return os.path.normpath(os.path.join(cwd, operands[0]))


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
            if not (re.fullmatch(r"\d+|-", target) or is_safe_path(target, cwd)):
                return True
        elif set(token) <= REDIRECT_CHARS and "<" in token:
            skip_next = True
        else:
            args.append(token)
    return args_write_outside_temp(args, cwd)


def args_write_outside_temp(args, cwd):
    git_env = []
    while args and (ASSIGNMENT.match(args[0]) or args[0] in WRAPPERS):
        wrapper = args.pop(0)
        if wrapper.startswith(("GIT_DIR=", "GIT_WORK_TREE=")):
            git_env.append(wrapper.split("=", 1)[1])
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
        return not written or not all(is_safe_path(arg, cwd) for arg in written)
    if program in {"sed", "perl"}:
        if not any(IN_PLACE_FLAG.match(arg) for arg in rest):
            return False
        edited = edited_files(rest)
        return not edited or not all(is_safe_path(arg, cwd) for arg in edited)
    if program == "git":
        subcommand, targets = git_invocation(rest, cwd)
        return subcommand in WORKTREE_MUTATING_GIT and not all(
            not EXPANSION.search(expand_home(target)) and is_safe_path(target, cwd)
            for target in targets + git_env
        )
    return False


def edited_files(args):
    operands, has_script, takes_value = [], False, False
    for arg in args:
        if takes_value:
            takes_value = False
        elif SCRIPT_FLAG.match(arg):
            has_script = takes_value = True
        elif ATTACHED_SCRIPT_FLAG.match(arg):
            has_script = True
        elif arg and not arg.startswith("-"):
            operands.append(arg)
    return operands if has_script else operands[1:]


def git_invocation(args, cwd):
    index, base, explicit = 0, cwd, {}
    while index < len(args) and args[index].startswith("-"):
        option, equals, value = args[index].partition("=")
        takes_next = not equals and option in GIT_OPTIONS_WITH_VALUE
        if takes_next:
            value = "".join(args[index + 1 : index + 2])
        if option == "-C":
            base = os.path.join(base, expand_home(value))
        elif option in {"--git-dir", "--work-tree"}:
            explicit[option] = value
        index += 2 if takes_next else 1
    targets = [os.path.join(base, expand_home(value)) for value in explicit.values()]
    if len(explicit) < 2:
        targets.append(base)
    return (args[index] if index < len(args) else None), targets


def command_writes_outside_temp(command, cwd):
    segments = split_segments(tokenize(HEREDOC.sub(r"\1", command)))
    has_subshell = any("(" in separator for separator, _ in segments)
    here, if_chain_broke = {cwd}, set()
    for separator, segment in segments:
        if separator not in ("", "&&"):
            here |= if_chain_broke
        if any(writes_outside_temp(segment, directory) for directory in here):
            return True
        if segment[:1] == ["cd"]:
            targets = {cd_target(segment[1:], directory) for directory in here}
            if_chain_broke |= here
            here = here | targets if has_subshell or "|" in separator else targets
    return False


def changes_files(payload):
    tool, tool_input, cwd = payload["tool_name"], payload["tool_input"], payload["cwd"]
    if tool in EDIT_TOOLS:
        return not is_safe_path(tool_input[EDIT_TOOLS[tool]], cwd)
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
