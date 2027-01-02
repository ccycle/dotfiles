use std::io::Read;

use serde::Deserialize;
use serde_json::Value;

use crate::git_ws::{herdr_json, load_all_entries};
use crate::model::{EnrichedEntry, LiveStatus, LiveWorkspace};
use crate::proc_util::{herdr_bin, run_cmd};
use crate::url_norm::normalize_url;

const ACCEPT_TIMEOUT_MS: u64 = 20_000;
const ANSWER_LINES: &str = "40";

#[derive(Deserialize)]
struct ReplyAgent {
    pane_id: String,
    workspace_id: Option<String>,
    cwd: Option<String>,
    agent_status: String,
}

fn herdr_result(args: &[&str], field: &str) -> Result<Value, String> {
    herdr_json(args, 5)
        .and_then(|v| v.get("result")?.get(field).cloned())
        .ok_or_else(|| {
            format!(
                "`herdr {}` failed; is the herdr server running?",
                args.join(" ")
            )
        })
}

fn describe(e: &EnrichedEntry) -> String {
    format!(
        "{} (branch {}, {})",
        e.entry
            .workspace_label
            .as_deref()
            .unwrap_or(&e.entry.entry_key),
        e.entry.branch.as_deref().unwrap_or("-"),
        e.live_status.as_str()
    )
}

fn resolve_workspace(url: &str) -> Result<EnrichedEntry, String> {
    let norm = normalize_url(url, None)?.norm_url.to_lowercase();
    let workspaces: Vec<LiveWorkspace> =
        serde_json::from_value(herdr_result(&["workspace", "list"], "workspaces")?)
            .map_err(|e| e.to_string())?;
    let mut matches: Vec<EnrichedEntry> = load_all_entries(true, Some(&workspaces))
        .into_iter()
        .filter(|e| {
            e.entry
                .links
                .iter()
                .any(|l| l.norm_url.to_lowercase() == norm)
        })
        .collect();
    let all = matches
        .iter()
        .map(describe)
        .collect::<Vec<_>>()
        .join("\n  ");
    matches.retain(|e| e.live_status == LiveStatus::Open);
    match matches.len() {
        1 => Ok(matches.remove(0)),
        0 if all.is_empty() => Err(format!("no workspace has this link: {norm}")),
        0 => Err(format!(
            "no open workspace has this link; candidates:\n  {all}"
        )),
        _ => Err(format!(
            "{} open workspaces have this link; candidates:\n  {}",
            matches.len(),
            matches
                .iter()
                .map(describe)
                .collect::<Vec<_>>()
                .join("\n  ")
        )),
    }
}

fn agents_of(ws_id: &str) -> Result<Vec<ReplyAgent>, String> {
    let agents: Vec<ReplyAgent> =
        serde_json::from_value(herdr_result(&["agent", "list"], "agents")?)
            .map_err(|e| e.to_string())?;
    Ok(agents
        .into_iter()
        .filter(|a| a.workspace_id.as_deref() == Some(ws_id))
        .collect())
}

fn pick_agent(entry: &EnrichedEntry) -> Result<ReplyAgent, String> {
    let label = describe(entry);
    let ws_id = entry
        .workspace_id
        .as_deref()
        .ok_or_else(|| format!("{label} has no live workspace id"))?;
    let mut agents = agents_of(ws_id)?;
    let canon = |p: Option<&str>| p.and_then(|p| std::fs::canonicalize(p).ok());
    let checkout = canon(entry.entry.checkout_path.as_deref());
    let in_checkout = |a: &ReplyAgent| checkout.is_some() && canon(a.cwd.as_deref()) == checkout;
    if agents.iter().filter(|a| in_checkout(a)).count() == 1 {
        agents.retain(in_checkout);
    }
    match agents.len() {
        1 => Ok(agents.remove(0)),
        0 => Err(format!("{label} has no agent")),
        n => Err(format!(
            "{label} has {n} agents and none alone runs in its checkout: {}",
            agents
                .iter()
                .map(|a| a.pane_id.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        )),
    }
}

fn current_status(pane: &str) -> Option<String> {
    herdr_json(&["agent", "get", pane], 5)?
        .get("result")?
        .get("agent")?
        .get("agent_status")?
        .as_str()
        .map(str::to_string)
}

pub fn cmd_reply(url: &str, wait_secs: Option<u64>) -> Result<(), String> {
    let mut text = String::new();
    std::io::stdin()
        .read_to_string(&mut text)
        .map_err(|e| format!("cannot read the message from stdin: {e}"))?;
    let text = text.trim();
    if text.is_empty() {
        return Err("the message on stdin is empty".into());
    }
    let entry = resolve_workspace(url)?;
    let agent = pick_agent(&entry)?;
    let label = describe(&entry);
    if !matches!(agent.agent_status.as_str(), "idle" | "done") {
        return Err(format!(
            "agent {} in {label} is {}; try again when it is idle",
            agent.pane_id, agent.agent_status
        ));
    }

    let hb = herdr_bin();
    let accept_ms = ACCEPT_TIMEOUT_MS.to_string();
    let sent = run_cmd(
        &hb,
        &[
            "agent",
            "prompt",
            &agent.pane_id,
            text,
            "--wait",
            "--until",
            "working",
            "--until",
            "blocked",
            "--until",
            "done",
            "--timeout",
            &accept_ms,
        ],
        None,
        ACCEPT_TIMEOUT_MS / 1000 + 5,
    );
    let accepted = sent.as_ref().is_some_and(|p| p.success())
        || matches!(
            current_status(&agent.pane_id).as_deref(),
            Some("working" | "blocked")
        );
    if !accepted {
        let err = sent.map(|p| p.stderr).unwrap_or_default();
        return Err(format!(
            "agent {} in {label} did not start on the message: {}",
            agent.pane_id,
            err.trim()
        ));
    }
    println!("Sent to {} in {label}", agent.pane_id);

    let Some(secs) = wait_secs else { return Ok(()) };
    let wait_ms = (secs * 1000).to_string();
    let finished = run_cmd(
        &hb,
        &[
            "agent",
            "wait",
            &agent.pane_id,
            "--until",
            "done",
            "--until",
            "idle",
            "--until",
            "blocked",
            "--timeout",
            &wait_ms,
        ],
        None,
        secs + 5,
    )
    .is_some_and(|p| p.success());
    if !finished {
        println!("Still working after {secs}s; latest output:");
    }
    let out = run_cmd(
        &hb,
        &[
            "agent",
            "read",
            &agent.pane_id,
            "--source",
            "recent",
            "--lines",
            ANSWER_LINES,
        ],
        None,
        5,
    )
    .filter(|p| p.success())
    .ok_or_else(|| format!("cannot read the output of agent {}", agent.pane_id))?;
    print!("{}", out.stdout);
    Ok(())
}
