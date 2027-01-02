#!/usr/bin/env python3
import json
import re
import sys

FENCE = re.compile(r"^ {0,3}(```|~~~).*?^ {0,3}\1[^\n]*$", re.S | re.M)
INLINE_CODE = re.compile(r"`[^`\n]*`")
URL = re.compile(r"\b\w+://\S+")
QUOTED = re.compile(r"「[^」]*」|『[^』]*』|“[^”]*”|\"[^\"\n]*\"")
NON_PROSE_LINE = re.compile(r"^\s*(#|>|\|)")
TRAILING_MARKUP = re.compile(r"[\s)）」』\]]+$")
JAPANESE_QUESTION = re.compile(r"(か|ますか|ですか|でしょうか|ましょうか|ませんか)[？?]$")
ENGLISH_QUESTION = re.compile(
    r"(?:^|[.!:]\s+|^\s*(?:[-*]|\d+\.)\s+)"
    r"(?:should|shall|do|does|would|could|can|may|want|is|are|which|what|how|ok)\b[^.!?\n]*\?$",
    re.I,
)
REASON = (
    "Your reply ends with a question to the user in plain text. "
    "Ask it with the AskUserQuestion tool instead, so the user can answer with one click "
    "(recommended option first, readable without the conversation). "
    "If it asks about reversible work, do not ask: do it and report. "
    "If AskUserQuestion is unavailable, end with a numbered plain-text question."
)


def last_paragraph(text):
    paragraphs = [p for p in re.split(r"\n\s*\n", FENCE.sub("", text)) if p.strip()]
    return paragraphs[-1] if paragraphs else ""


def ends_with_question(text):
    paragraph = last_paragraph(text)
    lines = [line for line in paragraph.splitlines() if line.strip()]
    if not lines or NON_PROSE_LINE.match(lines[-1]):
        return False
    tail = QUOTED.sub("", URL.sub("", INLINE_CODE.sub("", lines[-1])))
    tail = TRAILING_MARKUP.sub("", tail.replace("*", "").strip())
    return bool(JAPANESE_QUESTION.search(tail) or ENGLISH_QUESTION.search(tail))


def starts_turn(entry):
    if entry.get("type") != "user" or entry.get("isMeta") or entry.get("isSidechain"):
        return False
    content = entry["message"]["content"]
    if isinstance(content, str):
        return True
    return not any(block.get("type") == "tool_result" for block in content)


def last_turn(entries):
    turn = []
    for entry in entries:
        if starts_turn(entry):
            turn = []
        elif entry.get("type") == "assistant" and not entry.get("isSidechain"):
            turn.extend(entry["message"]["content"])
    return turn


def needs_question_tool(blocks):
    if any(b.get("type") == "tool_use" and b.get("name") == "AskUserQuestion" for b in blocks):
        return False
    texts = [b["text"] for b in blocks if b.get("type") == "text"]
    return bool(texts) and ends_with_question(texts[-1])


def read_entries(path):
    with open(path, encoding="utf-8") as transcript:
        return [json.loads(line) for line in transcript if line.strip()]


def main():
    payload = json.load(sys.stdin)
    if payload.get("stop_hook_active"):
        return
    if needs_question_tool(last_turn(read_entries(payload["transcript_path"]))):
        json.dump({"decision": "block", "reason": REASON}, sys.stdout)


if __name__ == "__main__":
    main()
