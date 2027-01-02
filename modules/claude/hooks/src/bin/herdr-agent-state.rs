use claude_hooks::json::truthy;
use claude_hooks::text::strip;
use serde_json::{Map, Value, json};
use std::io::{Read, Write};
use std::os::unix::net::UnixStream;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const SOURCE: &str = "herdr:claude";

fn non_empty_env(name: &str) -> Option<String> {
    std::env::var(name).ok().filter(|v| !v.is_empty())
}

fn non_empty_str<'a>(input: &'a Map<String, Value>, key: &str) -> Option<&'a str> {
    input.get(key).and_then(Value::as_str).filter(|s| !s.is_empty())
}

fn request(pane_id: &str, input: &Map<String, Value>) -> Option<Value> {
    if std::env::var_os("CURSOR_VERSION").is_some() || input.contains_key("cursor_version") {
        return None;
    }
    if input.get("hook_event_name").and_then(Value::as_str) != Some("SessionStart") {
        return None;
    }
    if input.get("agent_id").is_some_and(truthy) {
        return None;
    }
    let session_id = non_empty_str(input, "session_id")?;
    let now = SystemTime::now().duration_since(UNIX_EPOCH).expect("the clock is after 1970");
    let mut params = json!({
        "pane_id": pane_id,
        "source": SOURCE,
        "agent": "claude",
        "seq": now.as_nanos() as u64,
        "agent_session_id": session_id,
    });
    if let Some(path) = non_empty_str(input, "transcript_path") {
        params["agent_session_path"] = json!(path);
    }
    if let Some(source) = non_empty_str(input, "source") {
        params["session_start_source"] = json!(source);
    }
    let random = now.subsec_nanos() ^ std::process::id().wrapping_mul(2_654_435_761);
    Some(json!({
        "id": format!("{SOURCE}:{}:{:06}", now.as_millis(), random % 1_000_000),
        "method": "pane.report_agent_session",
        "params": params,
    }))
}

fn send(socket_path: &str, request: &Value) -> std::io::Result<()> {
    let mut client = UnixStream::connect(socket_path)?;
    client.set_read_timeout(Some(Duration::from_millis(500)))?;
    client.set_write_timeout(Some(Duration::from_millis(500)))?;
    client.write_all(format!("{request}\n").as_bytes())?;
    let _ = client.read(&mut [0u8; 4096]);
    Ok(())
}

fn main() {
    let mut content = String::new();
    let _ = std::io::stdin().read_to_string(&mut content);
    if std::env::args().nth(1).as_deref() != Some("session") || std::env::var("HERDR_ENV").as_deref() != Ok("1") {
        return;
    }
    let (Some(socket_path), Some(pane_id)) = (non_empty_env("HERDR_SOCKET_PATH"), non_empty_env("HERDR_PANE_ID")) else {
        return;
    };
    let input = if strip(&content).is_empty() {
        Map::new()
    } else {
        match serde_json::from_str(&content) {
            Ok(Value::Object(map)) => map,
            _ => Map::new(),
        }
    };
    if let Some(request) = request(&pane_id, &input) {
        let _ = send(&socket_path, &request);
    }
}
