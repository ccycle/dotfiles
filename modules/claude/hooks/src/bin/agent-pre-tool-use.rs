use claude_hooks::hook::read_payload;
use claude_hooks::json::{dumps, get, get_str, loads, truthy};
use claude_hooks::process::Run;
use claude_hooks::text::strip;
use claude_hooks::{Error, Result};
use serde_json::{Value, json};
use std::path::PathBuf;

const GUARDS: [&str; 4] = ["top-workspace-guard", "main-checkout-edit-guard", "one-pr-guard", "git-discard-guard"];
const PATH_KEY_SUFFIXES: [&str; 2] = ["path", "file"];
const UNRECOGNIZED_TARGET: &str = "<file named by unrecognized arguments>";

struct AgentTools {
    command: &'static [(&'static str, &'static str, Option<&'static str>)],
    file: &'static [&'static str],
}

fn agent_tools(agent: &str) -> Result<AgentTools> {
    match agent {
        "antigravity" => Ok(AgentTools {
            command: &[("run_command", "CommandLine", Some("Cwd"))],
            file: &[
                "write_file",
                "edit_file",
                "write_to_file",
                "replace_file_content",
                "multi_replace_file_content",
                "create_file",
                "delete_file",
                "rename_file",
                "apply_patch",
                "edit_notebook",
                "notebook_edit",
            ],
        }),
        "pi" => Ok(AgentTools { command: &[("bash", "command", None)], file: &["write", "edit"] }),
        "opencode" => Ok(AgentTools { command: &[("shell", "command", Some("workdir"))], file: &["write", "edit", "patch"] }),
        other => Err(Error::key(other)),
    }
}

fn claude_payloads(tools: &AgentTools, payload: &Value) -> Result<Vec<Value>> {
    let tool_call = get(payload, "toolCall")?;
    let tool = get_str(tool_call, "name")?;
    let empty = json!({});
    let args = tool_call.get("args").filter(|a| truthy(a)).unwrap_or(&empty);
    let cwd = get(payload, "cwd")?;
    if let Some((_, command_key, cwd_key)) = tools.command.iter().find(|(name, _, _)| *name == tool) {
        let command = get(args, command_key)?;
        let command_cwd = cwd_key.and_then(|key| args.get(key)).filter(|v| truthy(v)).unwrap_or(cwd);
        return Ok(vec![json!({"tool_name": "Bash", "tool_input": {"command": command}, "cwd": command_cwd})]);
    }
    if !tools.file.contains(&tool) {
        return Ok(Vec::new());
    }
    let map = args.as_object().ok_or_else(|| Error::new("TypeError", "'args' is not an object"))?;
    let mut paths: Vec<&str> = map
        .iter()
        .filter(|(key, _)| PATH_KEY_SUFFIXES.iter().any(|suffix| key.to_lowercase().ends_with(suffix)))
        .filter_map(|(_, value)| value.as_str().filter(|s| !s.is_empty()))
        .collect();
    if paths.is_empty() {
        paths.push(UNRECOGNIZED_TARGET);
    }
    Ok(paths
        .into_iter()
        .map(|path| json!({"tool_name": "Write", "tool_input": {"file_path": path}, "cwd": cwd}))
        .collect())
}

fn hooks_dir() -> Result<PathBuf> {
    let exe = std::env::current_exe().and_then(|p| p.canonicalize()).map_err(Error::os)?;
    Ok(exe.parent().expect("an executable has a parent directory").to_path_buf())
}

fn deny_reason(claude_payload: &Value) -> Result<Option<String>> {
    let dir = hooks_dir()?;
    let input = dumps(claude_payload);
    for guard in GUARDS {
        let guard_path = dir.join(guard).to_string_lossy().into_owned();
        let result = Run { input: Some(&input), ..Run::new(&[guard_path.as_str()]) }.output()?;
        if result.code != 0 {
            return Ok(Some(format!("{guard} failed (exit {}): {}", result.code, strip(&result.stderr))));
        }
        if !strip(&result.stdout).is_empty() {
            let output = get(&loads(&result.stdout)?, "hookSpecificOutput")?.clone();
            if get(&output, "permissionDecision")?.as_str() == Some("deny") {
                return Ok(Some(get_str(&output, "permissionDecisionReason")?.to_string()));
            }
        }
    }
    Ok(None)
}

fn reason() -> Result<Option<String>> {
    let agent = std::env::args().nth(1).ok_or_else(|| Error::new("IndexError", "list index out of range"))?;
    let tools = agent_tools(&agent)?;
    for claude_payload in claude_payloads(&tools, &read_payload()?)? {
        if let Some(reason) = deny_reason(&claude_payload)?.filter(|r| !r.is_empty()) {
            return Ok(Some(reason));
        }
    }
    Ok(None)
}

fn main() {
    let reason = reason().unwrap_or_else(|error| {
        Some(format!("Could not check this tool call against the herdr guards ({}).", error.described()))
    });
    if let Some(reason) = reason {
        print!("{}", dumps(&json!({"decision": "deny", "reason": reason})));
    }
}
