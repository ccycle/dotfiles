use claude_hooks::hook::{exit_on_error, read_payload};
use claude_hooks::json::{dumps, get, get_str, loads, truthy};
use claude_hooks::pr_command::matches;
use claude_hooks::text::{splitlines, strip};
use claude_hooks::{Error, Result};
use fancy_regex::Regex;
use serde_json::{Value, json};
use std::process::ExitCode;
use std::sync::LazyLock;

fn regex(pattern: &str) -> Regex {
    Regex::new(pattern).expect("the closing-question patterns are valid")
}

static FENCE: LazyLock<Regex> = LazyLock::new(|| regex(r"(?sm)^ {0,3}(```|~~~).*?^ {0,3}\1[^\n]*$"));
static PARAGRAPH_BREAK: LazyLock<Regex> = LazyLock::new(|| regex(r"\n\s*\n"));
static INLINE_CODE: LazyLock<Regex> = LazyLock::new(|| regex(r"`[^`\n]*`"));
static URL: LazyLock<Regex> = LazyLock::new(|| regex(r"\b\w+://\S+"));
static QUOTED: LazyLock<Regex> = LazyLock::new(|| regex(r#"「[^」]*」|『[^』]*』|“[^”]*”|"[^"\n]*""#));
static NON_PROSE_LINE: LazyLock<Regex> = LazyLock::new(|| regex(r"^\s*(#|>|\|)"));
static TRAILING_MARKUP: LazyLock<Regex> = LazyLock::new(|| regex(r"[\s)）」』\]]+$"));
static JAPANESE_QUESTION: LazyLock<Regex> =
    LazyLock::new(|| regex(r"(か|ますか|ですか|でしょうか|ましょうか|ませんか)[？?]$"));
static ENGLISH_QUESTION: LazyLock<Regex> = LazyLock::new(|| {
    regex(
        r"(?i)(?:^|[.!:]\s+|^\s*(?:[-*]|\d+\.)\s+)(?:should|shall|do|does|would|could|can|may|want|is|are|which|what|how|ok)\b[^.!?\n]*\?$",
    )
});
const REASON: &str = "Your reply ends with a question to the user in plain text. \
Ask it with the AskUserQuestion tool instead, so the user can answer with one click \
(recommended option first, readable without the conversation). \
If it asks about reversible work, do not ask: do it and report. \
If AskUserQuestion is unavailable, end with a numbered plain-text question.";

fn remove(pattern: &Regex, text: &str) -> String {
    pattern.replace_all(text, "").into_owned()
}

fn split<'a>(pattern: &Regex, text: &'a str) -> Vec<&'a str> {
    let mut parts = Vec::new();
    let mut last = 0;
    for found in pattern.find_iter(text).flatten() {
        parts.push(&text[last..found.start()]);
        last = found.end();
    }
    parts.push(&text[last..]);
    parts
}

fn last_paragraph(text: &str) -> String {
    let unfenced = remove(&FENCE, text);
    split(&PARAGRAPH_BREAK, &unfenced).into_iter().filter(|p| !strip(p).is_empty()).last().unwrap_or("").to_string()
}

fn ends_with_question(text: &str) -> bool {
    let paragraph = last_paragraph(text);
    let lines: Vec<&str> = splitlines(&paragraph).into_iter().filter(|line| !strip(line).is_empty()).collect();
    let Some(last) = lines.last() else {
        return false;
    };
    if matches(&NON_PROSE_LINE, last) {
        return false;
    }
    let tail = remove(&QUOTED, &remove(&URL, &remove(&INLINE_CODE, last)));
    let tail = remove(&TRAILING_MARKUP, strip(&tail.replace('*', "")));
    matches(&JAPANESE_QUESTION, &tail) || matches(&ENGLISH_QUESTION, &tail)
}

fn field_is(entry: &Value, key: &str, expected: &str) -> bool {
    entry.get(key).and_then(Value::as_str) == Some(expected)
}

fn flag(entry: &Value, key: &str) -> bool {
    entry.get(key).is_some_and(truthy)
}

fn content(entry: &Value) -> Result<&Value> {
    get(get(entry, "message")?, "content")
}

fn starts_turn(entry: &Value) -> Result<bool> {
    if !field_is(entry, "type", "user") || flag(entry, "isMeta") || flag(entry, "isSidechain") {
        return Ok(false);
    }
    Ok(match content(entry)? {
        Value::String(_) => true,
        blocks => !blocks.as_array().into_iter().flatten().any(|block| field_is(block, "type", "tool_result")),
    })
}

fn last_turn(entries: &[Value]) -> Result<Vec<Value>> {
    let mut turn = Vec::new();
    for entry in entries {
        if starts_turn(entry)? {
            turn.clear();
        } else if field_is(entry, "type", "assistant") && !flag(entry, "isSidechain") {
            let blocks = content(entry)?.as_array().ok_or_else(|| Error::new("TypeError", "assistant content is not a list"))?;
            turn.extend(blocks.iter().cloned());
        }
    }
    Ok(turn)
}

fn needs_question_tool(blocks: &[Value]) -> Result<bool> {
    if blocks.iter().any(|b| field_is(b, "type", "tool_use") && field_is(b, "name", "AskUserQuestion")) {
        return Ok(false);
    }
    let mut last_text = None;
    for block in blocks.iter().filter(|b| field_is(b, "type", "text")) {
        last_text = Some(get_str(block, "text")?);
    }
    Ok(last_text.is_some_and(ends_with_question))
}

fn read_entries(path: &str) -> Result<Vec<Value>> {
    let text = std::fs::read_to_string(path).map_err(Error::os)?;
    text.split_inclusive('\n').filter(|line| !strip(line).is_empty()).map(loads).collect()
}

fn run() -> Result<ExitCode> {
    let payload = read_payload()?;
    if flag(&payload, "stop_hook_active") {
        return Ok(ExitCode::SUCCESS);
    }
    if needs_question_tool(&last_turn(&read_entries(get_str(&payload, "transcript_path")?)?)?)? {
        print!("{}", dumps(&json!({"decision": "block", "reason": REASON})));
    }
    Ok(ExitCode::SUCCESS)
}

fn main() -> ExitCode {
    exit_on_error(run())
}
