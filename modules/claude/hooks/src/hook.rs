use crate::json::{dumps, loads};
use crate::{Error, Result};
use serde_json::{Value, json};
use std::io::Read;
use std::process::ExitCode;

pub fn read_payload() -> Result<Value> {
    let mut text = String::new();
    std::io::stdin().read_to_string(&mut text).map_err(Error::os)?;
    loads(&text)
}

pub fn decision(decision: &str, reason: &str) -> String {
    dumps(&json!({
        "hookSpecificOutput": {
            "hookEventName": "PreToolUse",
            "permissionDecision": decision,
            "permissionDecisionReason": reason,
        }
    }))
}

pub fn print_decision(decision_name: &str, reason: &str) {
    print!("{}", decision(decision_name, reason));
}

pub fn exit_on_error(result: Result<ExitCode>) -> ExitCode {
    result.unwrap_or_else(|error| {
        eprintln!("{}", error.described());
        ExitCode::from(1)
    })
}
