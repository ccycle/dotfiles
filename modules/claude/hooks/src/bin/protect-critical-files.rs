use claude_hooks::hook::{exit_on_error, print_decision, read_payload};
use claude_hooks::path::basename;
use claude_hooks::Result;
use serde_json::Value;
use std::process::ExitCode;

fn protected(name: &str) -> bool {
    let secrets_with = |suffix: &str| name.len() >= "secrets".len() + suffix.len() && name.starts_with("secrets") && name.ends_with(suffix);
    name == "flake.lock" || secrets_with(".yaml") || secrets_with(".yml") || secrets_with(".json")
}

fn run() -> Result<ExitCode> {
    let payload = read_payload()?;
    if !matches!(payload.get("tool_name").and_then(Value::as_str), Some("Edit" | "Write")) {
        return Ok(ExitCode::SUCCESS);
    }
    let file_path = payload.get("tool_input").and_then(|i| i.get("file_path")).and_then(Value::as_str).unwrap_or("");
    let name = basename(file_path);
    if protected(name) {
        print_decision(
            "deny",
            &format!(
                "{name} is a manually-managed file. Do not edit it directly. \
                 Use the appropriate tool (nix flake update, sops, etc.) instead."
            ),
        );
    }
    Ok(ExitCode::SUCCESS)
}

fn main() -> ExitCode {
    exit_on_error(run())
}
