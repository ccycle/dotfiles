import os
import re

EXECUTING_WORDS = {"bash", "sh", "zsh", "eval", "source", "."}
HEREDOC_START = re.compile(r"(?<!<)<<(?!<)-?\s*(['\"]?)([A-Za-z_][A-Za-z0-9_]*)\1")


def without_data_heredocs(text):
    kept, delimiter = [], None
    for line in text.split("\n"):
        if delimiter is not None:
            if line.strip() == delimiter:
                delimiter = None
            continue
        kept.append(line)
        start = HEREDOC_START.search(line)
        words = {os.path.basename(word) for word in line.split()}
        if start and not EXECUTING_WORDS.intersection(words):
            delimiter = start.group(2)
    return "\n".join(kept)


OPERATOR_CHARS = set("|&;()<>\n")
REDIRECT_CHARS = set("<>")


def shell_tokens(text):
    tokens, i = [], 0
    while i < len(text):
        if text[i] in " \t":
            i += 1
            continue
        j = i
        if text[i] == "#":
            j = text.find("\n", i)
            j = len(text) if j < 0 else j
            tokens.append(("comment", text[i:j], i, j))
        elif text[i] in OPERATOR_CHARS:
            while j < len(text) and text[j] in OPERATOR_CHARS:
                j += 1
            tokens.append(("op", text[i:j], i, j))
        else:
            while j < len(text) and text[j] not in OPERATOR_CHARS and text[j] not in " \t":
                if text[j] == "\\":
                    j += 2
                elif text[j] == "'":
                    j = text.index("'", j + 1) + 1
                elif text[j] == '"':
                    j += 1
                    while text[j] != '"':
                        j += 2 if text[j] == "\\" else 1
                    j += 1
                else:
                    j += 1
            tokens.append(("word", text[i:j], i, j))
        i = j
    return tokens


def commands_and_comments(tokens):
    commands, comments, words, next_is_redirect_target = [], [], [], False
    for kind, token, start, end in tokens:
        if kind == "comment":
            comments.append((start, end))
        elif kind == "op":
            if REDIRECT_CHARS.intersection(token):
                next_is_redirect_target = True
            else:
                commands.append(words)
                words = []
        elif next_is_redirect_target:
            next_is_redirect_target = False
        else:
            words.append((token, start, end))
    return [c for c in commands + [words] if c], comments
