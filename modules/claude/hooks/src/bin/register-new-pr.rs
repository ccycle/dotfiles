use claude_hooks::hook::{exit_on_error, read_payload};
use claude_hooks::json::{get, get_str};
use claude_hooks::pr_command::{PrAction, STATE_CHANGING_PR_ACTIONS, pr_action, remote};
use claude_hooks::process::{Run, which};
use claude_hooks::text::strip;
use claude_hooks::{Error, Result};
use fancy_regex::Regex;
use std::process::ExitCode;

fn created_prs(tool: &str, stdout: &str, cwd: &str) -> Result<Vec<(String, Option<String>)>> {
    if tool == "gh" {
        let gh_pr_url = Regex::new(r"https://github\.com/[\w.-]+/[\w.-]+/pull/\d+").unwrap();
        return Ok(gh_pr_url.find_iter(stdout).flatten().map(|m| (m.as_str().to_string(), None)).collect());
    }
    let fj_created = Regex::new(r"created pull request #\x{2068}?(\d+)\x{2069}?: \x{2068}?([^\x{2069}\n]*)").unwrap();
    let created: Vec<(String, String)> =
        fj_created.captures_iter(stdout).flatten().map(|c| (c[1].to_string(), c[2].to_string())).collect();
    if created.is_empty() {
        return Ok(Vec::new());
    }
    let origin = Run { timeout_seconds: Some(5), ..Run::new(&["git", "-C", cwd, "remote", "get-url", "origin"]) }.output()?;
    let Some((host, repo)) = remote(strip(&origin.stdout)) else {
        return Ok(Vec::new());
    };
    Ok(created
        .into_iter()
        .map(|(number, title)| (format!("https://{host}/{repo}/pulls/{number}"), Some(title)))
        .collect())
}

fn register(tool: &str, stdout: &str, cwd: &str) -> Result<ExitCode> {
    let prs = created_prs(tool, stdout, cwd)?;
    let mut errors = Vec::new();
    if prs.is_empty() {
        errors.push("could not read the new PR from the command output and origin remote".to_string());
    }
    for (url, title) in &prs {
        let mut args = vec!["herdr-attachments", "add", url, "--kind", "pr"];
        if let Some(title) = title.as_deref().filter(|t| !t.is_empty()) {
            args.extend(["--title", title]);
        }
        args.extend(["--added-by", "register-new-pr", "--cwd", cwd]);
        let add = Run { timeout_seconds: Some(20), ..Run::new(&args) }.output()?;
        if add.code != 0 {
            errors.push(format!("herdr-attachments add {url} failed: {}", strip(&add.stderr)));
        }
    }
    if errors.is_empty() {
        return Ok(ExitCode::SUCCESS);
    }
    eprintln!(
        "register-new-pr: {}. If the PR exists, register it: herdr-attachments add <pr-url> --kind pr --title \"<title>\"",
        errors.join("; ")
    );
    Ok(ExitCode::from(2))
}

fn run() -> Result<ExitCode> {
    let payload = read_payload()?;
    let found = if get_str(&payload, "tool_name")? == "Bash" {
        pr_action(get_str(get(&payload, "tool_input")?, "command")?)
    } else {
        None
    };
    let Some(found) = found else {
        return Ok(ExitCode::SUCCESS);
    };
    if std::env::var("HERDR_ENV").as_deref() != Ok("1") || !which("herdr-attachments") {
        return Ok(ExitCode::SUCCESS);
    }
    let (tool, action) = match found {
        PrAction::Parsed(tool, action) => (tool, action),
        PrAction::Fallback(_) => return Err(Error::value("not enough values to unpack (expected 2, got 1)")),
    };
    let cwd = get_str(&payload, "cwd")?;
    if action == "create" {
        return register(&tool, get_str(get(&payload, "tool_response")?, "stdout")?, cwd);
    }
    let mut args = vec!["herdr-attachments", "sync"];
    if STATE_CHANGING_PR_ACTIONS.contains(&action.as_str()) {
        args.push("--force");
    }
    args.extend(["--cwd", cwd]);
    Run { timeout_seconds: Some(20), ..Run::new(&args) }.output()?;
    Ok(ExitCode::SUCCESS)
}

fn main() -> ExitCode {
    exit_on_error(run())
}
