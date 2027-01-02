use claude_hooks::Result;
use claude_hooks::hook::{exit_on_error, read_payload};
use claude_hooks::path::basename;
use claude_hooks::pr_command::matches;
use claude_hooks::shell_text::without_data_heredocs;
use claude_hooks::shlex::{self, Lexer};
use claude_hooks::text::{split_whitespace, splitlines};
use fancy_regex::Regex;
use serde_json::Value;
use std::process::ExitCode;
use std::sync::LazyLock;

const SOPS_COMMANDS: [&str; 2] = ["sops", "sops-with-rbw"];
const SOPS_SAFE_SUBCOMMANDS: [&str; 6] = ["set", "unset", "updatekeys", "filestatus", "encrypt", "rotate"];
const SOPS_SAFE_FLAGS: [&str; 4] = ["-e", "--encrypt", "-r", "--rotate"];
const SOPS_INFO_FLAGS: [&str; 4] = ["--version", "-v", "--help", "-h"];
const SOPS_PLAINTEXT_SUBCOMMANDS: [&str; 4] = ["decrypt", "edit", "exec-env", "exec-file"];
const SECRET_PATH_SUBSTRINGS: [&str; 3] = ["/run/secrets/", "/run/secrets.d/", "/etc/nix/nix-access-tokens.conf"];
const COMMAND_PREFIXES: [&str; 7] = ["env", "exec", "command", "sudo", "nice", "nohup", "time"];
const SEPARATORS: [&str; 9] = ["|", "||", "&&", ";", "&", "(", ")", ";;", "|&"];
const ROTATE: &str = ".agents/skills/credentials-manager/scripts/secret-rotate.sh";
const BWS_AGENT: &str = "~/.claude/skills/bws/scripts/bws-agent";
const SHELLS: [&str; 3] = ["bash", "sh", "zsh"];
const EXISTENCE_TEST_OPERATORS: [&str; 4] = ["-e", "-s", "-f", "-L"];
static LITERAL_PATH: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[\w./@+-]+$").unwrap());
const LEXER: Lexer = Lexer { whitespace: " \t\r\n", punctuation: "();<>|&", commenters: "#" };

fn tokens_by_command_line(text: &str) -> Vec<Vec<String>> {
    let mut result = Vec::new();
    let mut pending = String::new();
    for line in splitlines(text) {
        pending = if pending.is_empty() { line.to_string() } else { format!("{pending}\n{line}") };
        if let Ok(tokens) = LEXER.tokens(&pending) {
            result.push(tokens);
            pending.clear();
        }
    }
    for line in splitlines(&pending) {
        result.push(split_whitespace(line).into_iter().map(String::from).collect());
    }
    result
}

fn command_word(segment: &[String]) -> Option<usize> {
    segment
        .iter()
        .position(|token| !(COMMAND_PREFIXES.contains(&token.as_str()) || (token.contains('=') && !token.starts_with('='))))
}

fn typed_scripts(segment: &[String]) -> Vec<String> {
    let Some(i) = command_word(segment) else {
        return Vec::new();
    };
    let args = &segment[i + 1..];
    let flag = if SHELLS.contains(&basename(&segment[i])) { "-c" } else { "send-text" };
    match args.iter().position(|a| a == flag) {
        Some(at) => args[at + 1..].to_vec(),
        None => Vec::new(),
    }
}

fn segments(text: &str, out: &mut Vec<Vec<String>>) {
    for tokens in tokens_by_command_line(text) {
        let mut segment = Vec::new();
        for token in tokens.into_iter().chain([";".to_string()]) {
            if !SEPARATORS.contains(&token.as_str()) {
                segment.push(token);
                continue;
            }
            let scripts = typed_scripts(&segment);
            out.push(std::mem::take(&mut segment));
            for script in scripts {
                segments(&script, out);
            }
        }
    }
}

fn has_decrypt_arg(args: &[String]) -> bool {
    args.iter().any(|arg| {
        SOPS_PLAINTEXT_SUBCOMMANDS.contains(&arg.as_str())
            || arg == "--decrypt"
            || arg.starts_with("--decrypt=")
            || (arg.starts_with('-') && !arg.starts_with("--") && arg[1..].contains('d'))
    })
}

fn shows_plaintext(segment: &[String]) -> bool {
    let Some(i) = command_word(segment) else {
        return false;
    };
    if !SOPS_COMMANDS.contains(&basename(&segment[i])) {
        return false;
    }
    let args = &segment[i + 1..];
    if args.is_empty() || has_decrypt_arg(args) {
        return true;
    }
    if args[0] == "help" || (args.len() == 1 && SOPS_INFO_FLAGS.contains(&args[0].as_str())) {
        return false;
    }
    if SOPS_SAFE_SUBCOMMANDS.contains(&args[0].as_str()) {
        return false;
    }
    !args.iter().any(|arg| SOPS_SAFE_FLAGS.contains(&arg.as_str()))
}

fn references_secret_path(segment: &[String]) -> Option<&'static str> {
    segment.iter().find_map(|token| SECRET_PATH_SUBSTRINGS.into_iter().find(|path| token.contains(path)))
}

fn only_tests_existence(segment: &[String]) -> bool {
    let operands = if segment.first().is_some_and(|t| t == "[") && segment.last().is_some_and(|t| t == "]") {
        &segment[1..segment.len() - 1]
    } else if segment.first().is_some_and(|t| t == "test") {
        &segment[1..]
    } else {
        return false;
    };
    operands.len() == 2 && EXISTENCE_TEST_OPERATORS.contains(&operands[0].as_str()) && matches(&LITERAL_PATH, &operands[1])
}

fn calls_bare_bws_secret(segment: &[String]) -> bool {
    command_word(segment).is_some_and(|i| basename(&segment[i]) == "bws" && segment[i + 1..].iter().any(|t| t == "secret"))
}

fn block_reason(segment: &[String]) -> Option<String> {
    let shown = shlex::join(segment);
    if shows_plaintext(segment) {
        return Some(format!(
            "Blocked: `{shown}` decrypts secrets to a screen or to output the agent can read. \
             To replace one key, run `{ROTATE} --key <name> --from-bws <project-id> <bws-key> <file>`, \
             or pre-type `{ROTATE} --key <name> --from-prompt <file>` for the user. \
             To list key names, run `yq 'keys' <file>` on the encrypted file. \
             Whole-file `sops edit` is for the user's own terminal only."
        ));
    }
    if calls_bare_bws_secret(segment) {
        return Some(format!(
            "Blocked: `{shown}` calls `bws secret` directly, without the machine-account token. \
             Use `{BWS_AGENT}`: `project list` shows project IDs, `keys <project-id>` lists key names, \
             `run <project-id> -- '<command>'` runs a command with the secrets as $KEY. \
             To copy one secret into a sops file, run `{ROTATE} --key <name> --from-bws <project-id> <bws-key> <file>`."
        ));
    }
    let secret_path = references_secret_path(segment)?;
    if only_tests_existence(segment) {
        return None;
    }
    Some(format!(
        "Blocked: `{shown}` references secret path `{secret_path}`. \
         Do not read rendered sops secrets or Nix access tokens into command output. \
         To check that one exists, run `test -e <path>` with a literal path and nothing else in that command."
    ))
}

fn run() -> Result<ExitCode> {
    let payload = read_payload()?;
    if payload.get("tool_name").and_then(Value::as_str) != Some("Bash") {
        return Ok(ExitCode::SUCCESS);
    }
    let command = payload.get("tool_input").and_then(|i| i.get("command")).and_then(Value::as_str).unwrap_or("");
    let mut found = Vec::new();
    segments(&without_data_heredocs(command), &mut found);
    if let Some(reason) = found.iter().find_map(|segment| block_reason(segment)) {
        eprintln!("{reason}");
        return Ok(ExitCode::from(2));
    }
    Ok(ExitCode::SUCCESS)
}

fn main() -> ExitCode {
    exit_on_error(run())
}
