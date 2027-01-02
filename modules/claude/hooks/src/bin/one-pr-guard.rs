use claude_hooks::hook::{exit_on_error, print_decision, read_payload};
use claude_hooks::json::{get, get_str, loads};
use claude_hooks::path::{expanduser, join2, realpath};
use claude_hooks::pr_command::{command_words, fallback_action, matches, pr_invocation, remote};
use claude_hooks::process::Run;
use claude_hooks::shell_text::without_data_heredocs;
use claude_hooks::text::{partition, quote_url_component, splitlines, strip};
use claude_hooks::{Error, Result};
use fancy_regex::Regex;
use serde_json::Value;
use std::process::ExitCode;
use std::sync::LazyLock;

const NEXT_STEP: &str = "One worktree carries one PR, in any state (open, merged, or closed). Push follow-up commits to that PR \
if it is still open; otherwise dispatch the work to a new worktree with the /herdr-worktree skill.";
static UNRESOLVED: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[$`]").unwrap());
static SWITCHED: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^(?:checkout: moving from (\S+) to \S+)$").unwrap());
static DETACHED: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^(?:[0-9a-f]{40}|HEAD)$").unwrap());

fn refused(message: impl Into<String>) -> Error {
    Error::new("Refused", message)
}

fn run(args: &[&str], cwd: &str) -> Result<String> {
    let result = Run { cwd: Some(cwd), timeout_seconds: Some(8), ..Run::new(args) }.output()?;
    if result.code != 0 {
        return Err(refused(format!(
            "Could not check for an existing PR: `{}` failed: {}",
            args.join(" "),
            strip(&result.stderr)
        )));
    }
    Ok(strip(&result.stdout).to_string())
}

fn option(words: &[String], names: &[&str]) -> Result<Option<String>> {
    for (i, word) in words.iter().enumerate() {
        let (name, joined, value) = partition(word, "=");
        if names.contains(&name) {
            let value = if joined { value } else { words.get(i + 1).map_or("", String::as_str) };
            if value.is_empty() || matches(&UNRESOLVED, value) {
                return Err(refused(format!("Write the value of {name} literally so the PR guard can check it.")));
            }
            return Ok(Some(value.to_string()));
        }
    }
    Ok(None)
}

fn committed_branches(cwd: &str, current: &str) -> Result<Vec<String>> {
    let dirs = run(&["git", "rev-parse", "--path-format=absolute", "--absolute-git-dir", "--git-common-dir"], cwd)?;
    let [git_dir, common_dir] = splitlines(&dirs)[..] else {
        return Err(Error::value("expected the git dir and the common dir"));
    };
    if realpath(git_dir)? == realpath(common_dir)? {
        return Ok(Vec::new());
    }
    let mut branch = current.to_string();
    let mut found = Vec::new();
    for subject in splitlines(&run(&["git", "log", "-g", "--format=%gs", "HEAD", "--"], cwd)?) {
        if let Some(switched) = SWITCHED.captures(subject).ok().flatten() {
            branch = switched[1].to_string();
        } else if (subject.starts_with("commit") || subject.starts_with("cherry-pick")) && !matches(&DETACHED, &branch) {
            found.push(branch.clone());
        }
    }
    Ok(found)
}

fn literal_repo(tool: &str, words: &[String]) -> Option<String> {
    option(words, &["--repo", if tool == "gh" { "-R" } else { "-r" }]).ok().flatten()
}

fn repositories(tool: &str, words: &[String], cwd: &str) -> Result<Vec<(String, String)>> {
    let mut remotes: Vec<(String, String)> = Vec::new();
    for name in splitlines(&run(&["git", "remote"], cwd)?) {
        if let Some((host, repo)) = remote(&run(&["git", "remote", "get-url", name], cwd)?) {
            if (host == "github.com") == (tool == "gh") {
                remotes.push((host, repo));
            }
        }
    }
    if remotes.is_empty() {
        return Err(refused(format!(
            "Could not check for an existing PR: {cwd} has no git remote that `{tool}` serves."
        )));
    }
    if let Some(named) = literal_repo(tool, words) {
        let parts: Vec<&str> = named.split('/').collect();
        let last_two = parts[parts.len().saturating_sub(2)..].join("/");
        return Ok(vec![(remotes[0].0.clone(), last_two)]);
    }
    let mut unique = Vec::new();
    for entry in remotes {
        if !unique.contains(&entry) {
            unique.push(entry);
        }
    }
    Ok(unique)
}

fn string_at<'a>(value: &'a Value, keys: &[&str]) -> Result<&'a str> {
    let mut current = value;
    for key in keys {
        current = get(current, key)?;
    }
    current.as_str().ok_or_else(|| Error::new("TypeError", format!("'{}' is not a string", keys.join("."))))
}

fn list(value: &Value) -> Result<&Vec<Value>> {
    value.as_array().ok_or_else(|| Error::new("TypeError", "expected a JSON list"))
}

fn existing_pr(tool: &str, host: &str, repo: &str, branch: &str, cwd: &str) -> Result<Option<String>> {
    if tool == "gh" {
        let repo_arg = format!("{host}/{repo}");
        let output = run(&["gh", "pr", "list", "--repo", &repo_arg, "--head", branch, "--state", "all", "--json", "url"], cwd)?;
        let found = loads(&output)?;
        return match list(&found)?.first() {
            Some(pr) => Ok(Some(string_at(pr, &["url"])?.to_string())),
            None => Ok(None),
        };
    }
    let url = format!(
        "https://{host}/api/v1/repos/{repo}/pulls?state=all&limit=50&head={}",
        quote_url_component(branch)
    );
    let found = loads(&run(&["curl", "-fsS", "--max-time", "5", &url], cwd)?)?;
    for pr in list(&found)? {
        if string_at(pr, &["head", "label"])? == branch {
            return Ok(Some(string_at(pr, &["html_url"])?.to_string()));
        }
    }
    Ok(None)
}

fn check(tool: &str, words: &[String], cwd: &str) -> Result<()> {
    let head_names: &[&str] = if tool == "gh" { &["--head", "-H"] } else { &["--head"] };
    let head = option(words, head_names)?;
    let current = run(&["git", "rev-parse", "--abbrev-ref", "HEAD"], cwd)?;
    let mut branches = vec![match &head {
        Some(head) => head.rsplit(':').next().unwrap_or_default().to_string(),
        None => current.clone(),
    }];
    branches.extend(committed_branches(cwd, &current)?);
    let targets = repositories(tool, words, cwd)?;
    let mut seen = Vec::new();
    for branch in branches {
        if seen.contains(&branch) {
            continue;
        }
        for (host, repo) in &targets {
            if let Some(url) = existing_pr(tool, host, repo, &branch, cwd)? {
                return Err(refused(format!("Branch {branch} of this worktree already has a PR: {url}. {NEXT_STEP}")));
            }
        }
        seen.push(branch);
    }
    Ok(())
}

fn check_command(command: &str, cwd: &str) -> Result<()> {
    let text = without_data_heredocs(command);
    let commands = match command_words(&text) {
        Ok(commands) => commands,
        Err(_) => {
            if fallback_action(&text).as_deref() == Some("create") {
                return Err(refused(
                    "Could not parse this command to check for an existing PR; pass the body with --body-file.",
                ));
            }
            return Ok(());
        }
    };
    let mut cwd = cwd.to_string();
    for words in commands {
        if (words[0] == "cd" || words[0] == "pushd") && words.len() > 1 {
            cwd = join2(&cwd, &expanduser(&words[1])?);
            continue;
        }
        let Some((tool, action)) = pr_invocation(&words) else {
            continue;
        };
        if action == "create" && !words.iter().any(|w| w == "--help" || w == "-h") {
            let directory = if tool == "fj" { option(&words, &["--cwd", "-C"])? } else { None };
            let target = match directory {
                Some(directory) => join2(&cwd, &directory),
                None => cwd.clone(),
            };
            check(&tool, &words, &target)?;
        }
    }
    Ok(())
}

fn run_hook() -> Result<ExitCode> {
    let payload = read_payload()?;
    if get_str(&payload, "tool_name")? != "Bash" {
        return Ok(ExitCode::SUCCESS);
    }
    let checked = get(&payload, "tool_input")
        .and_then(|input| get_str(input, "command"))
        .and_then(|command| check_command(command, get_str(&payload, "cwd")?));
    if let Err(error) = checked {
        let reason = if error.is("Refused") {
            error.message
        } else {
            format!("Could not check for an existing PR ({}).", error.described())
        };
        print_decision("deny", &reason);
    }
    Ok(ExitCode::SUCCESS)
}

fn main() -> ExitCode {
    exit_on_error(run_hook())
}
