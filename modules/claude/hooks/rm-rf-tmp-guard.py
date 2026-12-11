#!/usr/bin/env python3
import io
import json
import os
import re
import shlex
import sys

from shell_text import EXECUTING_WORDS, without_data_arguments, without_data_heredocs

OPTION = r"(?:-[rRfvd]+|--recursive|--force|--verbose)"
LITERAL = r"[A-Za-z0-9_./,:@%+=*?-]"
TARGET = rf"(?:/{LITERAL}*|[A-Za-z0-9_]{LITERAL}*|'/(?:{LITERAL}| )*'|\"/(?:{LITERAL}| )*\")"
SINGLE_PLAIN_RM = re.compile(rf"rm(?: +{OPTION})*(?: +--)?((?: +{TARGET})+) *")
RECURSIVE_RM_ANYWHERE = re.compile(r"(?<![\w-])rm\s+-\S*[rR]")
ANY_RM = re.compile(r"(?<![\w-])rm\b")
OPTION_WORD = re.compile(OPTION)
LITERAL_TARGET = re.compile(rf"/{LITERAL}*|[A-Za-z0-9_]{LITERAL}*")
LITERAL_ASSIGNMENT = re.compile(r"[A-Za-z_][A-Za-z0-9_]*=[A-Za-z0-9_./,:@%+=-]*")
VARIABLE = re.compile(r"\$(?:\{(\w+)\}|(\w+))")
SEPARATORS = {"|", "||", "&&", ";", "&", "(", ")", "|&"}
LEADING_KEYWORDS = {"do", "then", "else", "!"}
DIRECTORY_CHANGERS = {"cd", "pushd", "popd"}
GLOB = re.compile(r"[*?]")
DATA_COMMANDS = {"grep", "egrep", "fgrep", "rg", "echo", "printf"}
STRING_RUNNERS = EXECUTING_WORDS | {"ssh", "parallel"}
MESSAGE_FLAGS = {"-m", "--message", "--body", "--title"}
SHELL_PUNCTUATION = "();<>|&\n"
QUOTED_WORD = re.compile(r"\s")
SUBSTITUTION = re.compile(r"\$\(|`")
INSIDE_TMP = re.compile(
    rf"(?:{re.escape(os.path.realpath('/tmp'))}|/private/var/folders/[^/]+/[^/]+/T)/.+"
)
HERDR_WORKTREES = os.path.realpath(os.path.join(os.environ["HOME"], ".herdr", "worktrees"))


def real_removal_root(target, cwd):
    if {".", ".."}.intersection(target.split("/")):
        return None
    parent, name = os.path.split(os.path.join(cwd, target))
    if GLOB.search(parent) or "**" in name:
        return None
    real_parent = os.path.realpath(parent)
    removes_children_or_follows_symlink = name == "" or GLOB.search(name)
    return real_parent if removes_children_or_follows_symlink else os.path.join(real_parent, name)


def herdr_worktree_of(cwd):
    rel = os.path.relpath(os.path.realpath(cwd), HERDR_WORKTREES).split("/")
    if rel[0] in ("..", ".") or len(rel) < 2:
        return None
    root = os.path.join(HERDR_WORKTREES, rel[0], rel[1])
    return root if os.path.isfile(os.path.join(root, ".git")) else None


def strictly_inside_tmp(target, cwd):
    removed = real_removal_root(target, cwd)
    return target.startswith("/") and removed is not None and bool(INSIDE_TMP.fullmatch(removed))


def strictly_inside_worktree(target, cwd):
    root = herdr_worktree_of(cwd)
    removed = real_removal_root(target, cwd)
    if root is None or removed is None or not removed.startswith(root + "/"):
        return False
    return ".git" not in removed[len(root) + 1:].split("/")


def removes_only_disposable(command, cwd):
    plain = SINGLE_PLAIN_RM.fullmatch(command)
    return bool(plain) and all(
        strictly_inside_tmp(t, cwd) or strictly_inside_worktree(t, cwd)
        for t in shlex.split(plain.group(1))
    )


class CommentKeepsNewline(io.StringIO):
    def readline(self):
        line = super().readline()
        if line.endswith("\n"):
            self.seek(self.tell() - 1)
        return line


class WordStartCommentLexer(shlex.shlex):
    commenters = property(lambda self: "#" if self.state == " " else "", lambda self, _: None)


def command_segments(text):
    lexer = WordStartCommentLexer(CommentKeepsNewline(text), posix=True, punctuation_chars=SHELL_PUNCTUATION)
    lexer.whitespace = " \t"
    lexer.whitespace_split = True
    segment = []
    for token in list(lexer) + [";"]:
        if token in SEPARATORS or ("\n" in token and not token.strip(SHELL_PUNCTUATION)):
            yield segment
            segment = []
        else:
            segment.append(token)


def without_null_redirects(words):
    kept, i = [], 0
    while i < len(words):
        redirect = words[i : i + 2]
        if redirect in ([">", "/dev/null"], [">>", "/dev/null"], [">&", "1"], [">&", "2"]):
            if kept and kept[-1] in ("1", "2"):
                kept.pop()
            i += 2
        else:
            kept.append(words[i])
            i += 1
    return kept


def expanded(word, variables):
    return VARIABLE.sub(lambda m: variables.get(m.group(1) or m.group(2), "$"), word)


def removes_only_disposable_args(args, variables, cwd, directory_changed):
    targets, options_done = [], False
    for arg in args:
        if not options_done and arg == "--":
            options_done = True
        elif not options_done and OPTION_WORD.fullmatch(arg):
            continue
        else:
            options_done = True
            targets.append(expanded(arg, variables))
    return bool(targets) and all(
        LITERAL_TARGET.fullmatch(t)
        and (t.startswith("/") or not directory_changed)
        and (strictly_inside_tmp(t, cwd) or strictly_inside_worktree(t, cwd))
        for t in targets
    )


def reads_args_as_data(words):
    return bool(words) and (words[0] in DATA_COMMANDS or words[:2] == ["git", "commit"])


def is_message_value(i, words):
    return words[i].partition("=")[0] in MESSAGE_FLAGS or (i > 0 and words[i - 1] in MESSAGE_FLAGS)


def is_quoted_data(i, words):
    word = words[i]
    in_data_position = reads_args_as_data(words) or is_message_value(i, words)
    return in_data_position and bool(QUOTED_WORD.search(word)) and not SUBSTITUTION.search(word)


def text_that_may_run(text):
    try:
        segments = list(command_segments(text))
    except ValueError:
        return text
    if any(os.path.basename(w) in STRING_RUNNERS for s in segments if not reads_args_as_data(s) for w in s):
        return text
    return " ; ".join(" ".join(w for i, w in enumerate(s) if not is_quoted_data(i, s)) for s in segments)


def every_rm_removes_only_disposable(text, cwd):
    if "\n" in text or "\r" in text:
        return False
    try:
        segments = [without_null_redirects(s) for s in command_segments(text)]
    except ValueError:
        return False
    variables, removals, directory_changed = {}, [], False
    for words in segments:
        while words and words[0] in LEADING_KEYWORDS:
            words = words[1:]
        if not words:
            continue
        if all(LITERAL_ASSIGNMENT.fullmatch(w) for w in words):
            variables.update(w.split("=", 1) for w in words)
        elif words[0] == "rm":
            removals.append((words[1:], dict(variables)))
        elif words[0] in DIRECTORY_CHANGERS:
            directory_changed = True
    return len(removals) == len(ANY_RM.findall(text)) and all(
        removes_only_disposable_args(args, known, cwd, directory_changed)
        for args, known in removals
    )


def decide(command, cwd):
    if removes_only_disposable(command, cwd):
        return "allow", "every rm target is a literal path strictly inside a temporary directory or the current herdr worktree (outside .git)"
    text = without_data_arguments(without_data_heredocs(command))
    if RECURSIVE_RM_ANYWHERE.search(text_that_may_run(text)):
        if every_rm_removes_only_disposable(text, cwd):
            return None, None
        return "ask", "rm -r target outside a temporary directory or the current herdr worktree, or one the guard cannot resolve to a literal path, needs confirmation"
    return None, None


def main():
    payload = json.load(sys.stdin)
    if payload["tool_name"] != "Bash":
        return
    decision, reason = decide(payload["tool_input"]["command"], payload["cwd"])
    if decision:
        json.dump(
            {
                "hookSpecificOutput": {
                    "hookEventName": "PreToolUse",
                    "permissionDecision": decision,
                    "permissionDecisionReason": reason,
                }
            },
            sys.stdout,
        )


if __name__ == "__main__":
    main()
