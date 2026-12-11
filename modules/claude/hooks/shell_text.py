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


STRING_RUNNERS = EXECUTING_WORDS | {"ssh", "parallel"}
OPERATOR_CHARS = set("|&;()<>\n")
REDIRECT_CHARS = set("<>")
SUBSTITUTION_OPENERS = ("$(", "`", "<(", ">(")
LITERAL_QUOTED_WORD = re.compile(r"'([^']*)'|\"((?:[^\"\\$`]|\\.)*)\"")
QUOTING = re.compile(r"['\"\\]")
SUBSTITUTIONS_WITHOUT_CODE = re.compile(
    r"\s*(?:(?:s|y|tr)([^\w\s\\{}()<>\[\]])(?:\\[^{]|(?!\1)[^\\{])*\1(?:\\[^{]|(?!\1)[^\\{])*\1[A-Za-df-z0-9]*\s*(?:;\s*|$))+"
)
MESSAGE_FLAGS = {"-m", "--message", "--body", "--title"}
LONG_MESSAGE_FLAG_VALUE = re.compile(r"(?:--message|--body|--title)=(.*)", re.S)
PATTERN_PROGRAMS = {"grep", "egrep", "fgrep", "rg"}
PRINTING_PROGRAMS = {"echo", "printf", "jq"}
SUBSTITUTION_PROGRAMS = {"perl", "sed"}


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


def reads_data_arguments(command_words):
    program = command_words[0]
    return (
        program in PATTERN_PROGRAMS | PRINTING_PROGRAMS | SUBSTITUTION_PROGRAMS
        or command_words[:2] == ["git", "commit"]
    )


def is_data_argument(command_words, word, output_is_piped):
    long_flag_value = LONG_MESSAGE_FLAG_VALUE.fullmatch(word)
    quoted = LITERAL_QUOTED_WORD.fullmatch(long_flag_value.group(1) if long_flag_value else word)
    if not quoted:
        return False
    content = quoted.group(1) if quoted.group(1) is not None else quoted.group(2)
    program = command_words[0]
    if (
        long_flag_value
        or command_words[-1] in MESSAGE_FLAGS
        or command_words[:2] == ["git", "commit"]
        or program in PATTERN_PROGRAMS
    ):
        return True
    if output_is_piped:
        return False
    if program in PRINTING_PROGRAMS:
        return True
    return program in SUBSTITUTION_PROGRAMS and bool(SUBSTITUTIONS_WITHOUT_CODE.fullmatch(content))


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


def without_data_arguments(text):
    if any(opener in text for opener in SUBSTITUTION_OPENERS):
        return text
    try:
        tokens = shell_tokens(text)
    except (ValueError, IndexError):
        return text
    commands, comments = commands_and_comments(tokens)
    command_words = [[token for token, _, _ in command] for command in commands]
    if any(
        os.path.basename(QUOTING.sub("", word)) in STRING_RUNNERS
        for words in command_words
        if not reads_data_arguments(words)
        for word in words
    ):
        return text
    output_is_piped = any(kind == "op" and "|" in op and op != "||" for kind, op, _, _ in tokens)
    replacements = [(start, end, "") for start, end in comments]
    for command, words in zip(commands, command_words):
        for i, (token, start, end) in enumerate(command[1:], 1):
            if is_data_argument(words[:i], token, output_is_piped):
                replacements.append((start, end, "''"))
    for start, end, replacement in sorted(replacements, reverse=True):
        text = text[:start] + replacement + text[end:]
    return text
