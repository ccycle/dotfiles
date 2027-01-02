use claude_hooks::hook::{exit_on_error, print_decision, read_payload};
use claude_hooks::json::{get, get_str};
use claude_hooks::path::{isdir, join2};
use claude_hooks::process::Run;
use claude_hooks::text::split_whitespace;
use claude_hooks::{Result, shlex};
use fancy_regex::Regex;
use std::process::ExitCode;

const REASON: &str = "This command discards worktree changes (git reset --hard / checkout . / restore .) \
while `git status --porcelain` is non-empty, and an earlier step in a chain may fail \
and leave edits behind. Run it as its own command after you commit, or after \
`git stash push -u -m <unique-tag>`.";

fn target_dir_for_match(match_text: &str, cwd: &str) -> String {
    let tokens = shlex::split(match_text)
        .unwrap_or_else(|_| split_whitespace(match_text).into_iter().map(String::from).collect());
    let mut target = cwd.to_string();
    let mut i = 1;
    while i < tokens.len() {
        let tok = tokens[i].as_str();
        if matches!(tok, "reset" | "checkout" | "restore") {
            break;
        }
        if tok == "-C" && i + 1 < tokens.len() {
            target = join2(&target, &tokens[i + 1]);
            i += 2;
            continue;
        }
        if let Some(dir) = tok.strip_prefix("-C").filter(|d| !d.is_empty()) {
            target = join2(&target, dir);
        }
        i += 1;
    }
    target
}

fn has_uncommitted_changes(cwd: &str) -> Result<bool> {
    if !isdir(cwd) {
        return Ok(false);
    }
    let status = Run { cwd: Some(cwd), ..Run::new(&["git", "status", "--porcelain"]) }.output()?;
    Ok(status.code == 0 && !status.stdout.is_empty())
}

fn run() -> Result<ExitCode> {
    let discards_worktree = Regex::new(
        r"\bgit\b[^;&|\n]*\breset\b[^;&|\n]*\s--hard\b|\bgit\b[^;&|\n]*\b(?:checkout|restore)\b[^;&|\n]*\s\.(?=\s|$|[;&|])",
    )
    .unwrap();
    let payload = read_payload()?;
    if get_str(&payload, "tool_name")? != "Bash" {
        return Ok(ExitCode::SUCCESS);
    }
    let command = get_str(get(&payload, "tool_input")?, "command")?;
    let cwd = get_str(&payload, "cwd")?;
    for found in discards_worktree.find_iter(command).flatten() {
        if has_uncommitted_changes(&target_dir_for_match(found.as_str(), cwd))? {
            print_decision("deny", REASON);
            break;
        }
    }
    Ok(ExitCode::SUCCESS)
}

fn main() -> ExitCode {
    exit_on_error(run())
}
