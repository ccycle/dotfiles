use crate::path::basename;
use crate::shell_text::{commands, shell_tokens};
use crate::Result;
use fancy_regex::Regex;
use std::sync::LazyLock;

pub const STATE_CHANGING_PR_ACTIONS: [&str; 4] = ["create", "merge", "close", "ready"];
const PR_ACTIONS: [&str; 8] = ["create", "merge", "close", "ready", "view", "status", "checks", "list"];
pub static PR_ACTION_FALLBACK: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(&format!(r"\b(?:fj|gh)\b[^;&|\n]*\bpr\s+({})\b", PR_ACTIONS.join("|"))).unwrap()
});
const NO_EFFECT_FLAGS: [&str; 4] = ["--web", "-w", "--help", "-h"];
pub static REMOTE_URL: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(?:(?:\w+://)?(?:[^@/]*@)?([^/:]+)(?::\d+/|[:/])(.+?)(?:\.git)?/?)$").unwrap());
static ASSIGNMENT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[A-Za-z_]\w*=").unwrap());

pub fn matches(regex: &Regex, text: &str) -> bool {
    regex.is_match(text).unwrap_or(false)
}

pub fn remote(url: &str) -> Option<(String, String)> {
    let captures = REMOTE_URL.captures(url).ok().flatten()?;
    Some((captures[1].to_string(), captures[2].to_string()))
}

pub fn fallback_action(text: &str) -> Option<String> {
    let captures = PR_ACTION_FALLBACK.captures(text).ok().flatten()?;
    Some(captures[1].to_string())
}

pub fn command_words(command: &str) -> Result<Vec<Vec<String>>> {
    Ok(commands(shell_tokens(command)?)
        .into_iter()
        .map(|words| words.into_iter().map(|w| w.replace(['\'', '"'], "")).collect())
        .collect())
}

pub fn pr_invocation(words: &[String]) -> Option<(String, String)> {
    let mut words = words;
    while words.len() > 1 && matches(&ASSIGNMENT, &words[0]) {
        words = &words[1..];
    }
    let tool = basename(&words[0]);
    if tool != "fj" && tool != "gh" {
        return None;
    }
    (1..words.len().saturating_sub(1))
        .find(|&i| words[i] == "pr" && PR_ACTIONS.contains(&words[i + 1].as_str()))
        .map(|i| (tool.to_string(), words[i + 1].clone()))
}

pub enum PrAction {
    Parsed(String, String),
    Fallback(String),
}

pub fn pr_action(command: &str) -> Option<PrAction> {
    let Ok(all) = command_words(command) else {
        return fallback_action(command).map(PrAction::Fallback);
    };
    let mut found = None;
    for words in all {
        let invocation =
            if words.iter().any(|w| NO_EFFECT_FLAGS.contains(&w.as_str())) { None } else { pr_invocation(&words) };
        if let Some((tool, action)) = &invocation {
            if action == "create" {
                return Some(PrAction::Parsed(tool.clone(), action.clone()));
            }
        }
        found = found.or(invocation);
    }
    found.map(|(tool, action)| PrAction::Parsed(tool, action))
}
