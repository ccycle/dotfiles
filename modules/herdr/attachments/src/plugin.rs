use std::env;
use std::process::Command;
use std::sync::OnceLock;

use clap::ValueEnum;
use regex::Regex;
use serde_json::Value;

use crate::config::AppConfig;
use crate::git_ws::{list_live_workspaces, resolve_target};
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

#[derive(Debug, Clone, PartialEq, Eq)]
enum ParsedHerdrLink {
    Workspace(String),
    Agent(String),
}

fn parse_herdr_link(url: &str) -> Option<ParsedHerdrLink> {
    static WS_RE: OnceLock<Regex> = OnceLock::new();
    let ws_re = WS_RE.get_or_init(|| {
        Regex::new(r"\A(?:herdr://|https?://herdr\.invalid/)workspace/([A-Za-z0-9._-]{1,64})\z")
            .expect("valid workspace link regex")
    });
    if let Some(caps) = ws_re.captures(url) {
        return Some(ParsedHerdrLink::Workspace(caps[1].to_string()));
    }
    static AGENT_RE: OnceLock<Regex> = OnceLock::new();
    let agent_re = AGENT_RE.get_or_init(|| {
        Regex::new(r"\A(?:herdr://|https?://herdr\.invalid/)agent/([a-z][a-z0-9_-]{0,31})\z")
            .expect("valid agent link regex")
    });
    if let Some(caps) = agent_re.captures(url) {
        return Some(ParsedHerdrLink::Agent(caps[1].to_string()));
    }
    None
}

pub fn cmd_plugin_open_link() -> Result<(), (u8, String)> {
    let herdr = env::var("HERDR_BIN_PATH")
        .ok()
        .filter(|s| !s.is_empty())
        .ok_or_else(|| {
            (
                1,
                "HERDR_BIN_PATH is not set; run this as a herdr plugin action".to_string(),
            )
        })?;
    let url = env::var("HERDR_PLUGIN_CLICKED_URL")
        .ok()
        .filter(|s| !s.is_empty())
        .ok_or_else(|| {
            (
                1,
                "HERDR_PLUGIN_CLICKED_URL is not set; this action only handles link clicks"
                    .to_string(),
            )
        })?;

    match parse_herdr_link(&url) {
        Some(ParsedHerdrLink::Workspace(label)) => {
            let ids: Vec<String> = list_live_workspaces()
                .into_iter()
                .filter(|w| w.label.as_deref() == Some(label.as_str()))
                .filter_map(|w| w.workspace_id)
                .collect();
            match ids.as_slice() {
                [id] => {
                    let status = Command::new(&herdr)
                        .args(["workspace", "focus", id])
                        .status()
                        .map_err(|e| (1, format!("failed to run {herdr}: {e}")))?;
                    if status.success() {
                        Ok(())
                    } else {
                        Err((
                            status.code().unwrap_or(1) as u8,
                            format!("herdr workspace focus failed for '{label}'"),
                        ))
                    }
                }
                [] => Err((2, format!("no workspace labelled '{label}'"))),
                many => Err((
                    3,
                    format!("label '{label}' matches several workspaces ({})", many.join("\t")),
                )),
            }
        }
        Some(ParsedHerdrLink::Agent(name)) => {
            let status = Command::new(&herdr)
                .args(["agent", "focus", &name])
                .status()
                .map_err(|e| (1, format!("failed to run {herdr}: {e}")))?;
            if status.success() {
                Ok(())
            } else {
                Err((
                    status.code().unwrap_or(1) as u8,
                    format!("herdr agent focus failed for '{name}'"),
                ))
            }
        }
        None => Err((
            64,
            "rejected URL; expected herdr://workspace/<label> or herdr://agent/<name>".to_string(),
        )),
    }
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

    #[test]
    fn parses_and_rejects_herdr_links() {
        assert_eq!(
            parse_herdr_link("herdr://workspace/top"),
            Some(ParsedHerdrLink::Workspace("top".to_string()))
        );
        assert_eq!(
            parse_herdr_link("http://herdr.invalid/workspace/feat-1.2_3"),
            Some(ParsedHerdrLink::Workspace("feat-1.2_3".to_string()))
        );
        assert_eq!(
            parse_herdr_link("https://herdr.invalid/agent/claude"),
            Some(ParsedHerdrLink::Agent("claude".to_string()))
        );
        for bad in [
            "herdr://workspace/top\nherdr://workspace/top",
            "herdr://workspace/top;id",
            "herdr://workspace/top/../x",
            "herdr://agent/-h",
            "herdr://agent/Claude",
            "http://herdr.invalid.evil.example/workspace/top",
            "file:///etc/passwd",
        ] {
            assert_eq!(parse_herdr_link(bad), None, "should reject {bad:?}");
        }
    }
}
