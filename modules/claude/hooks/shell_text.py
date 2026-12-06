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
