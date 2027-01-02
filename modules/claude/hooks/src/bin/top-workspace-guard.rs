use claude_hooks::error::python_list_repr;
use claude_hooks::hook::{exit_on_error, print_decision, read_payload};
use claude_hooks::json::{get, get_str, loads};
use claude_hooks::path::{basename, home, join2, normpath};
use claude_hooks::pr_command::matches;
use claude_hooks::process::Run;
use claude_hooks::shlex::Lexer;
use claude_hooks::text::partition;
use claude_hooks::{Error, Result};
use fancy_regex::{Captures, Regex};
use serde_json::Value;
use std::collections::BTreeSet;
use std::process::ExitCode;
use std::sync::LazyLock;

const TOP_LABEL: &str = "top";
const SAFE_WRITE_ROOTS: [&str; 7] =
    ["/tmp", "/private/tmp", "/var/folders", "/private/var/folders", "/dev/null", "/dev/stdout", "/dev/stderr"];
const SEPARATOR_CHARS: &str = ";&|\n()";
const REDIRECT_CHARS: &str = "<>&|";
const DESTINATION_LAST: [&str; 4] = ["cp", "install", "rsync", "ln"];
const WRAPPERS: [&str; 9] = ["sudo", "env", "command", "exec", "nohup", "time", "nice", "xargs", "builtin"];
const SHELLS: [&str; 3] = ["bash", "sh", "zsh"];
const FILE_MUTATORS: [&str; 14] = [
    "tee", "cp", "mv", "rm", "touch", "mkdir", "rmdir", "ln", "install", "truncate", "patch", "chmod", "chown", "rsync",
];
const WORKTREE_MUTATING_GIT: [&str; 17] = [
    "add", "apply", "am", "checkout", "cherry-pick", "clean", "commit", "merge", "mv", "pull", "rebase", "reset",
    "restore", "revert", "rm", "stash", "switch",
];
const GIT_OPTIONS_WITH_VALUE: [&str; 5] = ["-C", "-c", "--git-dir", "--work-tree", "--namespace"];
const UNKNOWN_DIR: &str = "/unknown-directory";
const LEXER: Lexer = Lexer { whitespace: " \t\r", punctuation: ";&|\n<>()", commenters: "" };

static HEREDOC: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?s)(<<-?\s*(['"]?)(\w+)\2[^\n]*)\n.*?\n[ \t]*\3[ \t]*(?=\n|$)"#).unwrap()
});
static IN_PLACE_FLAG: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^-[A-Za-z]*i|^--in-place").unwrap());
static ASSIGNMENT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[A-Za-z_]\w*=").unwrap());
static HOME_PREFIX: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^(~|\$HOME|\$\{HOME\})(?=/|$)").unwrap());
static EXPANSION: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[$`]").unwrap());
static SCRIPT_FLAG: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^-[^-i]*[eEf]$|^--(expression|file)$").unwrap());
static ATTACHED_SCRIPT_FLAG: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^-[^-i]*[eEf].|^--(expression|file)=").unwrap());
static FD_OR_DASH: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^(?:\d+|-)$").unwrap());

const DENY_REASON: &str = "This session runs in the herdr top workspace, which only dispatches work: it must not change \
files outside a temporary directory. Hand the change to its own herdr worktree with the \
/herdr-worktree skill. Write dispatch prompt files under an absolute /tmp path. \
For a change the user already approved that cannot go to a worktree (deleting a state file, a sudo \
command), prepare the command with the /herdr-tab-handoff skill instead of suggesting `!`.";

fn all_chars_in(token: &str, set: &str) -> bool {
    token.chars().all(|c| set.contains(c))
}

fn expand_home(path: &str) -> Result<String> {
    match HOME_PREFIX.find(path).ok().flatten() {
        Some(found) => Ok(format!("{}{}", home()?, &path[found.end()..])),
        None => Ok(path.to_string()),
    }
}

fn is_safe_path(path: &str, cwd: &str) -> Result<bool> {
    let path = expand_home(path)?;
    if path.split('/').any(|part| part == "..") || path.starts_with(['$', '`']) {
        return Ok(false);
    }
    let absolute = normpath(&join2(cwd, &path));
    let memory = Regex::new(&format!(r"^{}/\.claude/projects/[^/]+/memory(/|$)", fancy_regex::escape(&home()?))).unwrap();
    Ok(matches(&memory, &absolute)
        || SAFE_WRITE_ROOTS.iter().any(|root| absolute == *root || absolute.starts_with(&format!("{root}/"))))
}

fn all_safe<'a>(paths: impl IntoIterator<Item = &'a String>, cwd: &str) -> Result<bool> {
    for path in paths {
        if !is_safe_path(path, cwd)? {
            return Ok(false);
        }
    }
    Ok(true)
}

fn split_segments(tokens: Vec<String>) -> Vec<(String, Vec<String>)> {
    let mut segments = Vec::new();
    let mut separator = String::new();
    let mut current = Vec::new();
    for token in tokens {
        if !token.is_empty() && all_chars_in(&token, SEPARATOR_CHARS) {
            if !current.is_empty() {
                segments.push((std::mem::take(&mut separator), std::mem::take(&mut current)));
            }
            let stripped = token.replace('\n', "");
            separator.push_str(if stripped.is_empty() { ";" } else { &stripped });
        } else {
            current.push(token);
        }
    }
    segments.push((separator, current));
    segments
}

fn cd_target(args: &[String], cwd: &str) -> Result<String> {
    let mut operands = Vec::new();
    for arg in args.iter().filter(|a| !a.starts_with('-')) {
        operands.push(expand_home(arg)?);
    }
    if operands.len() != 1 || matches(&EXPANSION, &operands[0]) || operands[0].split('/').any(|p| p == "..") {
        return Ok(UNKNOWN_DIR.to_string());
    }
    Ok(normpath(&join2(cwd, &operands[0])))
}

fn writes_outside_temp(segment: &[String], cwd: &str) -> Result<bool> {
    let mut args = Vec::new();
    let mut skip_next = false;
    for (index, token) in segment.iter().enumerate() {
        if skip_next {
            skip_next = false;
            continue;
        }
        if all_chars_in(token, REDIRECT_CHARS) && token.contains('>') {
            let target = segment.get(index + 1).map_or("", String::as_str);
            skip_next = true;
            if !(matches(&FD_OR_DASH, target) || is_safe_path(target, cwd)?) {
                return Ok(true);
            }
        } else if all_chars_in(token, REDIRECT_CHARS) && token.contains('<') {
            skip_next = true;
        } else {
            args.push(token.clone());
        }
    }
    args_write_outside_temp(args, cwd)
}

fn args_write_outside_temp(mut args: Vec<String>, cwd: &str) -> Result<bool> {
    let mut git_env = Vec::new();
    while !args.is_empty() && (matches(&ASSIGNMENT, &args[0]) || WRAPPERS.contains(&args[0].as_str())) {
        let wrapper = args.remove(0);
        if wrapper.starts_with("GIT_DIR=") || wrapper.starts_with("GIT_WORK_TREE=") {
            git_env.push(wrapper.split_once('=').map(|(_, v)| v.to_string()).unwrap_or_default());
        }
        while WRAPPERS.contains(&wrapper.as_str()) && args.first().is_some_and(|a| a.starts_with('-')) {
            args.remove(0);
        }
    }
    let Some(first) = args.first() else {
        return Ok(false);
    };
    let program = basename(first);
    let rest = &args[1..];
    let operands: Vec<String> = rest.iter().filter(|a| !a.starts_with('-')).cloned().collect();
    if SHELLS.contains(&program) && rest.iter().any(|a| a == "-c") {
        let at = rest.iter().position(|a| a == "-c").expect("checked above");
        return match rest.get(at + 1) {
            None => Ok(true),
            Some(script) => command_writes_outside_temp(script, cwd),
        };
    }
    if FILE_MUTATORS.contains(&program) {
        let written = if DESTINATION_LAST.contains(&program) { &operands[operands.len().saturating_sub(1)..] } else { &operands[..] };
        return Ok(written.is_empty() || !all_safe(written, cwd)?);
    }
    if program == "sed" || program == "perl" {
        if !rest.iter().any(|a| matches(&IN_PLACE_FLAG, a)) {
            return Ok(false);
        }
        let edited = edited_files(rest);
        return Ok(edited.is_empty() || !all_safe(&edited, cwd)?);
    }
    if program == "git" {
        let (subcommand, targets) = git_invocation(rest, cwd)?;
        if !subcommand.is_some_and(|s| WORKTREE_MUTATING_GIT.contains(&s.as_str())) {
            return Ok(false);
        }
        for target in targets.iter().chain(&git_env) {
            if matches(&EXPANSION, &expand_home(target)?) || !is_safe_path(target, cwd)? {
                return Ok(true);
            }
        }
        return Ok(false);
    }
    Ok(false)
}

fn edited_files(args: &[String]) -> Vec<String> {
    let mut operands = Vec::new();
    let mut has_script = false;
    let mut takes_value = false;
    for arg in args {
        if takes_value {
            takes_value = false;
        } else if matches(&SCRIPT_FLAG, arg) {
            has_script = true;
            takes_value = true;
        } else if matches(&ATTACHED_SCRIPT_FLAG, arg) {
            has_script = true;
        } else if !arg.is_empty() && !arg.starts_with('-') {
            operands.push(arg.clone());
        }
    }
    if has_script { operands } else { operands.into_iter().skip(1).collect() }
}

fn git_invocation(args: &[String], cwd: &str) -> Result<(Option<String>, Vec<String>)> {
    let mut index = 0;
    let mut base = cwd.to_string();
    let mut explicit: Vec<(String, String)> = Vec::new();
    while index < args.len() && args[index].starts_with('-') {
        let (option, equals, value) = partition(&args[index], "=");
        let takes_next = !equals && GIT_OPTIONS_WITH_VALUE.contains(&option);
        let value = if takes_next { args.get(index + 1).cloned().unwrap_or_default() } else { value.to_string() };
        if option == "-C" {
            base = join2(&base, &expand_home(&value)?);
        } else if option == "--git-dir" || option == "--work-tree" {
            match explicit.iter_mut().find(|(name, _)| name == option) {
                Some(entry) => entry.1 = value,
                None => explicit.push((option.to_string(), value)),
            }
        }
        index += if takes_next { 2 } else { 1 };
    }
    let mut targets = Vec::new();
    for (_, value) in &explicit {
        targets.push(join2(&base, &expand_home(value)?));
    }
    if explicit.len() < 2 {
        targets.push(base);
    }
    Ok((args.get(index).cloned(), targets))
}

fn strip_heredoc_bodies(command: &str) -> String {
    HEREDOC.replace_all(command, |caps: &Captures| caps[1].to_string()).into_owned()
}

fn command_writes_outside_temp(command: &str, cwd: &str) -> Result<bool> {
    let segments = split_segments(LEXER.tokens(&strip_heredoc_bodies(command))?);
    let has_subshell = segments.iter().any(|(separator, _)| separator.contains('('));
    let mut here: BTreeSet<String> = BTreeSet::from([cwd.to_string()]);
    let mut if_chain_broke: BTreeSet<String> = BTreeSet::new();
    for (separator, segment) in &segments {
        if !(separator.is_empty() || separator == "&&") {
            here.extend(if_chain_broke.iter().cloned());
        }
        for directory in &here {
            if writes_outside_temp(segment, directory)? {
                return Ok(true);
            }
        }
        if segment.first().is_some_and(|t| t == "cd") {
            let mut targets = BTreeSet::new();
            for directory in &here {
                targets.insert(cd_target(&segment[1..], directory)?);
            }
            if_chain_broke.extend(here.iter().cloned());
            if has_subshell || separator.contains('|') {
                here.extend(targets);
            } else {
                here = targets;
            }
        }
    }
    Ok(false)
}

fn edit_tool_path_key(tool: &str) -> Option<&'static str> {
    match tool {
        "Edit" | "Write" => Some("file_path"),
        "NotebookEdit" => Some("notebook_path"),
        _ => None,
    }
}

fn changes_files(payload: &Value) -> Result<bool> {
    let tool = get_str(payload, "tool_name")?;
    let tool_input = get(payload, "tool_input")?;
    let cwd = get_str(payload, "cwd")?;
    if let Some(key) = edit_tool_path_key(tool) {
        return Ok(!is_safe_path(get_str(tool_input, key)?, cwd)?);
    }
    if tool != "Bash" {
        return Ok(false);
    }
    match command_writes_outside_temp(get_str(tool_input, "command")?, cwd) {
        Err(error) if error.is("ValueError") => Ok(true),
        other => other,
    }
}

fn in_top_workspace() -> Result<bool> {
    if std::env::var("HERDR_ENV").as_deref() != Ok("1") {
        return Ok(false);
    }
    let workspace_id = std::env::var("HERDR_WORKSPACE_ID").map_err(|_| Error::key("HERDR_WORKSPACE_ID"))?;
    let args = ["herdr", "workspace", "get", workspace_id.as_str()];
    let workspace = Run::new(&args).output()?;
    if workspace.code != 0 {
        return Err(Error::new(
            "CalledProcessError",
            format!("Command '{}' returned non-zero exit status {}.", python_list_repr(&args), workspace.code),
        ));
    }
    let parsed = loads(&workspace.stdout)?;
    let label = get(get(get(&parsed, "result")?, "workspace")?, "label")?;
    Ok(label.as_str() == Some(TOP_LABEL))
}

fn run() -> Result<ExitCode> {
    let payload = read_payload()?;
    if !changes_files(&payload)? {
        return Ok(ExitCode::SUCCESS);
    }
    match in_top_workspace() {
        Err(error) => print_decision(
            "deny",
            &format!(
                "Could not tell whether this session runs in the herdr top workspace ({}); file changes are refused until it can.",
                error.described()
            ),
        ),
        Ok(true) => print_decision("deny", DENY_REASON),
        Ok(false) => {}
    }
    Ok(ExitCode::SUCCESS)
}

fn main() -> ExitCode {
    exit_on_error(run())
}
