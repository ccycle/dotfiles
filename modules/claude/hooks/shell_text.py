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
SUBSTITUTION_OPENERS = ("$(", "`", "<(", ">(")
LITERAL_QUOTED_WORD = re.compile(r"'([^']*)'|\"((?:[^\"\\$`]|\\.)*)\"")
SUBSTITUTIONS_WITHOUT_CODE = re.compile(
    r"\s*(?:(?:s|y|tr)([^\w\s\\{}()<>\[\]])(?:\\[^{]|(?!\1)[^\\{])*\1(?:\\[^{]|(?!\1)[^\\{])*\1[A-Za-df-z0-9]*\s*(?:;\s*|$))+"
)
SEARCH_PATTERN_PROGRAMS = {"grep", "rg"}
FILTER_PROGRAMS = {"jq"}
SUBSTITUTION_PROGRAMS = {"perl", "sed"}


def shell_tokens(text):
    tokens, i = [], 0
    while i < len(text):
        if text[i] in " \t":
            i += 1
            continue
        j = i
        if text[i] in OPERATOR_CHARS:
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


def is_data_argument(program, word, output_is_piped):
    quoted = LITERAL_QUOTED_WORD.fullmatch(word)
    if not quoted:
        return False
    content = quoted.group(1) if quoted.group(1) is not None else quoted.group(2)
    if program in SEARCH_PATTERN_PROGRAMS:
        return True
    if output_is_piped:
        return False
    if program in FILTER_PROGRAMS:
        return True
    return program in SUBSTITUTION_PROGRAMS and bool(SUBSTITUTIONS_WITHOUT_CODE.fullmatch(content))


def without_data_arguments(text):
    if any(opener in text for opener in SUBSTITUTION_OPENERS):
        return text
    try:
        tokens = shell_tokens(text)
    except (ValueError, IndexError):
        return text
    output_is_piped = any(kind == "op" and "|" in op and op != "||" for kind, op, _, _ in tokens)
    data_spans, program, at_command_start, next_is_redirect_target = [], None, True, False
    for kind, token, start, end in tokens:
        if kind == "op":
            if REDIRECT_CHARS.intersection(token):
                next_is_redirect_target = True
            else:
                program, at_command_start = None, True
        elif next_is_redirect_target:
            next_is_redirect_target = False
        elif at_command_start:
            program, at_command_start = token, False
        elif is_data_argument(program, token, output_is_piped):
            data_spans.append((start, end))
    for start, end in reversed(data_spans):
        text = text[:start] + "''" + text[end:]
    return text
