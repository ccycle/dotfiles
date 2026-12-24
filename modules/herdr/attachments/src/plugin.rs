use std::env;
use std::process::Command;

use clap::ValueEnum;
use serde_json::Value;

use crate::config::AppConfig;
use crate::git_ws::resolve_target;
use crate::model::PickerMode;
use crate::proc_util::herdr_bin;
use crate::sync::sync_entry;

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum PluginEvent {
    WorkspaceFocused,
}

fn extract_workspace_id_from_event(event_json: &str) -> Option<String> {
    let payload: Value = serde_json::from_str(event_json).ok()?;
    let data = payload.get("data").unwrap_or(&payload);
    data.get("workspace")
        .and_then(|w| w.get("workspace_id"))
        .and_then(Value::as_str)
        .or_else(|| data.get("workspace_id").and_then(Value::as_str))
        .or_else(|| {
            payload
                .get("workspace")
                .and_then(|w| w.get("workspace_id"))
                .and_then(Value::as_str)
        })
        .or_else(|| payload.get("workspace_id").and_then(Value::as_str))
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

pub fn cmd_plugin_event(event: PluginEvent, config: &AppConfig) -> Result<(), String> {
    match event {
        PluginEvent::WorkspaceFocused => {
            if !config.sync.on_focus {
                return Ok(());
            }
            let ws_id = env::var("HERDR_PLUGIN_EVENT_JSON")
                .ok()
                .and_then(|raw| extract_workspace_id_from_event(&raw))
                .or_else(|| {
                    env::var("HERDR_WORKSPACE_ID")
                        .ok()
                        .filter(|s| !s.is_empty())
                });
            let Some(ws_id) = ws_id else {
                return Ok(());
            };
            let ctx = resolve_target(Some(&ws_id), None)?;
            let _ = sync_entry(&ctx, false, config)?;
            Ok(())
        }
    }
}

pub fn cmd_plugin_open_picker(mode: PickerMode) -> Result<(), String> {
    let plugin_id = env::var("HERDR_PLUGIN_ID")
        .ok()
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "herdr-attachments".to_string());
    let entrypoint = match mode {
        PickerMode::Current => "picker-current",
        PickerMode::All => "picker-all",
    };
    let mut args = vec![
        "plugin".to_string(),
        "pane".to_string(),
        "open".to_string(),
        "--plugin".to_string(),
        plugin_id,
        "--entrypoint".to_string(),
        entrypoint.to_string(),
        "--focus".to_string(),
    ];
    if let Ok(ws_id) = env::var("HERDR_WORKSPACE_ID")
        && !ws_id.is_empty()
    {
        args.push("--workspace".to_string());
        args.push(ws_id);
    }
    let hb = herdr_bin();
    let status = Command::new(&hb)
        .args(&args)
        .status()
        .map_err(|e| format!("failed to run {hb}: {e}"))?;
    if !status.success() {
        return Err(format!(
            "herdr plugin pane open exited with status {}",
            status.code().unwrap_or(1)
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_workspace_id_from_event_shapes() {
        assert_eq!(
            extract_workspace_id_from_event(r#"{"data":{"workspace_id":"w1"}}"#).as_deref(),
            Some("w1")
        );
        assert_eq!(
            extract_workspace_id_from_event(r#"{"data":{"workspace":{"workspace_id":"w2"}}}"#)
                .as_deref(),
            Some("w2")
        );
        assert_eq!(
            extract_workspace_id_from_event(r#"{"workspace_id":"w3"}"#).as_deref(),
            Some("w3")
        );
        assert_eq!(extract_workspace_id_from_event(r#"{}"#), None);
    }
}
