import os
import re

from shell_text import commands_and_comments, shell_tokens

STATE_CHANGING_PR_ACTIONS = ("create", "merge", "close", "ready")
STATE_READING_PR_ACTIONS = ("view", "status", "checks", "list")
PR_ACTIONS = STATE_CHANGING_PR_ACTIONS + STATE_READING_PR_ACTIONS
PR_ACTION_FALLBACK = re.compile(r"\b(?:fj|gh)\b[^;&|\n]*\bpr\s+(" + "|".join(PR_ACTIONS) + r")\b")
QUOTES = re.compile(r"['\"]")
NO_EFFECT_FLAGS = {"--web", "-w", "--help", "-h"}
REMOTE_URL = re.compile(r"(?:\w+://)?(?:[^@/]*@)?([^/:]+)(?::\d+/|[:/])(.+?)(?:\.git)?/?")
ASSIGNMENT = re.compile(r"[A-Za-z_]\w*=")


def command_words(command):
    commands, _ = commands_and_comments(shell_tokens(command))
    return [[QUOTES.sub("", token) for token, _, _ in tokens] for tokens in commands]


def pr_invocation(words):
    while len(words) > 1 and ASSIGNMENT.match(words[0]):
        words = words[1:]
    tool = os.path.basename(words[0])
    if tool in ("fj", "gh"):
        for i in range(1, len(words) - 1):
            if words[i] == "pr" and words[i + 1] in PR_ACTIONS:
                return tool, words[i + 1]
    return None


def pr_action(command):
    try:
        commands = command_words(command)
    except (ValueError, IndexError):
        match = PR_ACTION_FALLBACK.search(command)
        return match.groups() if match else None
    found = None
    for words in commands:
        invocation = None if NO_EFFECT_FLAGS.intersection(words) else pr_invocation(words)
        if invocation and invocation[1] == "create":
            return invocation
        found = found or invocation
    return found
