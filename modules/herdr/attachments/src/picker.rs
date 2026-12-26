use std::collections::{BTreeMap, HashSet};
use std::env;
use std::fs::{self, File};
use std::io::{self, BufRead, IsTerminal, Read, Write};
use std::path::Path;
use std::process::{Command, Stdio};
use std::str::FromStr;

use rustyline::error::ReadlineError;
use tempfile::Builder;

use crate::config::AppConfig;
use crate::git_ws::{
    context_from_workspace, enrich_entry, index_workspaces, list_live_agents,
    list_live_workspaces, load_all_entries, resolve_target_with_workspaces,
};
use crate::model::{
    Entry, Link, LinkKind, PickerMode, PickerState, TargetContext, ToggleField, pr_headline,
};
use crate::proc_util::{copy_url, herdr_bin, open_url, run_cmd};
use crate::store::{
    default_entry, load_entry, load_entry_strict, lock_entry, note_path, note_text_for, notes_dir,
    realpath_str, save_entry,
};
use crate::sync::{push_metadata, record_pr_state, sync_all_workspaces, sync_entry};
use crate::url_norm::{
    ParsedUrl, edit_link, edit_links_bulk, file_uri_to_path, move_link_in_entry, normalize_url,
    remove_link_from_entry, remove_links_from_entry, upsert_link,
};

const ANSI_RESET: &str = "\x1b[0m";
const ANSI_BOLD: &str = "\x1b[1m";
const ANSI_DIM: &str = "\x1b[2m";
const ANSI_CYAN: &str = "\x1b[36m";
const ANSI_GREEN: &str = "\x1b[32m";
const ANSI_YELLOW: &str = "\x1b[33m";
const ANSI_MAGENTA: &str = "\x1b[35m";
const ANSI_BLUE: &str = "\x1b[34m";
const ANSI_RED: &str = "\x1b[31m";

const LINK_KEYS_HELP: &str =
    "ctrl-a/l/d: add/edit/delete link | shift-tab: select | shift-arrows: reorder | ctrl-e: note";

fn status_color(agent_status: &str) -> &'static str {
    match agent_status {
        "blocked" => ANSI_RED,
        "working" => ANSI_YELLOW,
        "idle" | "done" => ANSI_GREEN,
        _ => ANSI_DIM,
    }
}

fn state_icon(agent_status: &str) -> String {
    let glyph = match agent_status {
        "blocked" | "working" | "done" => "●",
        "idle" => "○",
        _ => "·",
    };
    format!("{}{glyph}{ANSI_RESET}", status_color(agent_status))
}

fn kind_color(kind: LinkKind) -> &'static str {
    match kind {
        LinkKind::Pr => ANSI_MAGENTA,
        LinkKind::Issue => ANSI_CYAN,
        LinkKind::Report => ANSI_BLUE,
        LinkKind::Preview => ANSI_GREEN,
        LinkKind::Note | LinkKind::Doc | LinkKind::Ref => ANSI_YELLOW,
    }
}

fn pr_tone_ansi(link: &Link) -> Option<String> {
    if link.kind != LinkKind::Pr {
        return None;
    }
    pr_headline(link.pr_state, link.pr_status.as_ref()).map(|(_, tone)| tone.ansi())
}

fn link_tag_color(link: &Link) -> String {
    pr_tone_ansi(link).unwrap_or_else(|| kind_color(link.kind).to_string())
}

fn pr_status_display(link: &Link) -> String {
    let Some(color) = pr_tone_ansi(link) else {
        return String::new();
    };
    let Some((headline, _)) = pr_headline(link.pr_state, link.pr_status.as_ref()) else {
        return String::new();
    };
    let facts: Vec<&str> = link
        .pr_status
        .map(|s| s.labels())
        .unwrap_or_default()
        .into_iter()
        .filter(|&l| l != headline)
        .collect();
    let detail = if facts.is_empty() {
        String::new()
    } else {
        format!(" {ANSI_DIM}({}){ANSI_RESET}", facts.join(" · "))
    };
    format!("{color}{ANSI_BOLD}{headline}{ANSI_RESET}{detail} ")
}

pub fn flatten_text(text: &str, max_len: usize) -> String {
    let collapsed = text.split_whitespace().collect::<Vec<_>>().join(" ");
    collapsed.chars().take(max_len).collect()
}

fn format_note_display(note_body: &str) -> String {
    let lines: Vec<&str> = note_body
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect();
    if lines.is_empty() {
        return String::new();
    }
    let trimmed_first = lines[0].trim_start_matches(['#', ' ']).trim();
    let first_line = if trimmed_first.is_empty() {
        lines[0]
    } else {
        trimmed_first
    };
    let rest = flatten_text(&lines[1..].join(" "), 4000);
    if !rest.is_empty() {
        format!("{ANSI_YELLOW}[note]{ANSI_RESET} {first_line}  {ANSI_DIM}{rest}{ANSI_RESET}")
    } else {
        format!("{ANSI_YELLOW}[note]{ANSI_RESET} {first_line}")
    }
}

pub fn linked_md_body(url: &str, max_bytes: usize) -> String {
    let Some(path) = file_uri_to_path(url) else {
        return String::new();
    };
    let is_md = path
        .extension()
        .and_then(|s| s.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("md"));
    if !is_md || !path.is_file() {
        return String::new();
    }
    let Ok(mut file) = File::open(&path) else {
        return String::new();
    };
    let mut buf = vec![0u8; max_bytes];
    let Ok(n) = file.read(&mut buf) else {
        return String::new();
    };
    buf.truncate(n);
    let text = String::from_utf8_lossy(&buf);
    flatten_text(&text, 4000)
}

pub fn render_picker_lines(state: &PickerState) -> Vec<String> {
    let workspaces = list_live_workspaces();

    let entries = match state.mode {
        PickerMode::Current => {
            let raw = state
                .current_key
                .as_deref()
                .and_then(|k| load_entry(k, None))
                .or_else(|| state.current_ctx.as_ref().map(default_entry));
            match raw {
                Some(entry) => vec![enrich_entry(entry, &index_workspaces(&workspaces))],
                None => Vec::new(),
            }
        }
        PickerMode::All => load_all_entries(state.archived, Some(&workspaces)),
    };

    let mut lines = Vec::new();
    for enriched in entries {
        let entry = &enriched.entry;
        let key = &entry.entry_key;
        let ws_id = enriched.workspace_id.as_deref().unwrap_or("");
        let checkout = entry.checkout_path.as_deref().unwrap_or("");
        let live_status = enriched.live_status.as_str();
        let agent_status = if enriched.agent_status.is_empty() {
            live_status
        } else {
            enriched.agent_status.as_str()
        };
        let ws_label = entry
            .workspace_label
            .as_deref()
            .filter(|s| !s.is_empty())
            .or_else(|| entry.branch.as_deref().filter(|s| !s.is_empty()))
            .unwrap_or(key.as_str());
        let note_body = note_text_for(entry);
        let note_body = note_body.trim();

        match state.mode {
            PickerMode::Current => {
                for link in &entry.links {
                    let tag = link
                        .link_ref
                        .as_deref()
                        .filter(|s| !s.is_empty())
                        .unwrap_or_else(|| link.kind.as_str());
                    let col = link_tag_color(link);
                    let title = flatten_text(&link.title, 4000);
                    let url = link.url.as_str();
                    let md_snippet = linked_md_body(url, 4096);
                    let extra = if md_snippet.is_empty() {
                        String::new()
                    } else {
                        format!("  {ANSI_DIM}{md_snippet}{ANSI_RESET}")
                    };
                    let pr = pr_status_display(link);
                    let display = if !title.is_empty() {
                        format!(
                            "{col}[{tag}]{ANSI_RESET} {pr}{title}  {ANSI_DIM}{url}{ANSI_RESET}{extra}"
                        )
                    } else {
                        format!("{col}[{tag}]{ANSI_RESET} {pr}{url}{extra}")
                    };
                    lines.push(
                        [key.as_str(), "link", url, ws_id, checkout, live_status, &display]
                            .join("\t"),
                    );
                }
                if !note_body.is_empty() {
                    let display = format_note_display(note_body);
                    lines.push(
                        [key.as_str(), "note", "", ws_id, checkout, live_status, &display]
                            .join("\t"),
                    );
                } else if entry.links.is_empty() {
                    let flat_summary = flatten_text(&entry.summary, 4000);
                    let summary = if flat_summary.is_empty() {
                        "(no links yet — ctrl-a: add link, ctrl-e: add note, ctrl-r: sync PR)"
                    } else {
                        flat_summary.as_str()
                    };
                    let display = format!("{ANSI_DIM}{summary}{ANSI_RESET}");
                    lines.push(
                        [key.as_str(), "note", "", ws_id, checkout, live_status, &display]
                            .join("\t"),
                    );
                }
            }
            PickerMode::All => {
                let ws_badge =
                    format!("{} {ANSI_BOLD}{ws_label}{ANSI_RESET}", state_icon(agent_status));
                for link in &entry.links {
                    let tag = link
                        .link_ref
                        .as_deref()
                        .filter(|s| !s.is_empty())
                        .unwrap_or_else(|| link.kind.as_str());
                    let kc = link_tag_color(link);
                    let raw_title = if !link.title.is_empty() {
                        link.title.as_str()
                    } else {
                        entry.summary.as_str()
                    };
                    let title = flatten_text(raw_title, 4000);
                    let url = link.url.as_str();
                    let md_snippet = linked_md_body(url, 4096);
                    let extra = if md_snippet.is_empty() {
                        String::new()
                    } else {
                        format!("  {ANSI_DIM}{md_snippet}{ANSI_RESET}")
                    };
                    let detail = if !title.is_empty() {
                        format!("{title} {ANSI_DIM}{url}{ANSI_RESET}{extra}")
                    } else {
                        format!("{url}{extra}")
                    };
                    let pr = pr_status_display(link);
                    let display = format!("{ws_badge}  {kc}[{tag}]{ANSI_RESET} {pr}{detail}");
                    lines.push(
                        [key.as_str(), "link", url, ws_id, checkout, live_status, &display]
                            .join("\t"),
                    );
                }
                if !note_body.is_empty() {
                    let note_display = format_note_display(note_body);
                    let display = format!("{ws_badge}  {note_display}");
                    lines.push(
                        [key.as_str(), "note", "", ws_id, checkout, live_status, &display]
                            .join("\t"),
                    );
                } else if entry.links.is_empty() {
                    let flat_summary = flatten_text(&entry.summary, 4000);
                    let summary = if flat_summary.is_empty() {
                        "(note)"
                    } else {
                        flat_summary.as_str()
                    };
                    let display = format!("{ws_badge}  {ANSI_DIM}{summary}{ANSI_RESET}");
                    lines.push(
                        [
                            key.as_str(),
                            "workspace",
                            "",
                            ws_id,
                            checkout,
                            live_status,
                            &display,
                        ]
                        .join("\t"),
                    );
                }
            }
        }
    }

    if lines.is_empty() && state.mode == PickerMode::All {
        let display = format!("{ANSI_DIM}(no recorded workspace contents){ANSI_RESET}");
        lines.push(["", "empty", "", "", "", "", &display].join("\t"));
    }
    lines
}

pub fn render_picker_header(state: &PickerState) -> String {
    match state.mode {
        PickerMode::Current => {
            let current_key = state.current_key.as_deref().unwrap_or("");
            let entry = state.current_key.as_deref().and_then(|k| load_entry(k, None));
            let label = entry
                .as_ref()
                .and_then(|e| e.workspace_label.as_deref())
                .filter(|s| !s.is_empty())
                .or_else(|| {
                    state
                        .current_ctx
                        .as_ref()
                        .and_then(|c| c.workspace_label.as_deref())
                        .filter(|s| !s.is_empty())
                })
                .unwrap_or(current_key);
            let flat_summary = entry
                .as_ref()
                .map(|e| flatten_text(&e.summary, 4000))
                .unwrap_or_default();
            let summary = if flat_summary.is_empty() {
                "(no summary)"
            } else {
                flat_summary.as_str()
            };
            format!(
                "CURRENT: {label} | {summary}\n\
                 Enter: open | Tab: all | ctrl-y: copy | ctrl-r: sync PR\n\
                 {LINK_KEYS_HELP}"
            )
        }
        PickerMode::All => {
            let arch_flag = if state.archived { "ON" } else { "OFF" };
            format!(
                "ALL WORKSPACES | ctrl-h: archived {arch_flag}\n\
                 Enter: focus | Tab: current | ctrl-o: open | ctrl-y: copy\n\
                 {LINK_KEYS_HELP}"
            )
        }
    }
}

pub fn load_picker_state(state_file: Option<&str>) -> PickerState {
    let Some(sf) = state_file.filter(|s| !s.is_empty()) else {
        return PickerState::default();
    };
    fs::read_to_string(sf)
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

pub fn cmd_picker_lines(state_file: &str) -> Result<(), String> {
    let text =
        fs::read_to_string(state_file).map_err(|e| format!("failed to read state file: {e}"))?;
    let state: PickerState =
        serde_json::from_str(&text).map_err(|e| format!("invalid state file: {e}"))?;
    for line in render_picker_lines(&state) {
        println!("{line}");
    }
    Ok(())
}

pub fn cmd_picker_header(state_file: &str) -> Result<(), String> {
    let text =
        fs::read_to_string(state_file).map_err(|e| format!("failed to read state file: {e}"))?;
    let state: PickerState =
        serde_json::from_str(&text).map_err(|e| format!("invalid state file: {e}"))?;
    println!("{}", render_picker_header(&state));
    Ok(())
}

pub fn cmd_picker_toggle(
    state_file: &str,
    field: ToggleField,
    lines_file: Option<&str>,
    header_file: Option<&str>,
) -> Result<(), String> {
    let text =
        fs::read_to_string(state_file).map_err(|e| format!("failed to read state file: {e}"))?;
    let mut state: PickerState =
        serde_json::from_str(&text).map_err(|e| format!("invalid state file: {e}"))?;
    match field {
        ToggleField::Mode => {
            state.mode = match state.mode {
                PickerMode::Current => PickerMode::All,
                PickerMode::All => PickerMode::Current,
            };
        }
        ToggleField::Archived => {
            state.archived = !state.archived;
        }
    }
    let out =
        serde_json::to_string(&state).map_err(|e| format!("failed to serialize state: {e}"))?;
    fs::write(state_file, out).map_err(|e| format!("failed to write state file: {e}"))?;
    if let Some(lf) = lines_file {
        let mut content = String::new();
        for line in render_picker_lines(&state) {
            content.push_str(&line);
            content.push('\n');
        }
        fs::write(lf, content).map_err(|e| format!("failed to write lines file: {e}"))?;
    }
    if let Some(hf) = header_file {
        let mut content = render_picker_header(&state);
        content.push('\n');
        fs::write(hf, content).map_err(|e| format!("failed to write header file: {e}"))?;
    }
    Ok(())
}

pub fn cmd_preview(entry_key: &str, selected_url: &str) {
    if entry_key.is_empty() {
        println!("No workspace entry selected.");
        return;
    }
    let Some(entry) = load_entry(entry_key, None) else {
        println!("No recorded links or notes for {entry_key} yet.");
        println!("Press ctrl-a to add a link or ctrl-e to add a note.");
        return;
    };
    let workspaces = list_live_workspaces();
    let enriched = enrich_entry(entry, &index_workspaces(&workspaces));
    let e = &enriched.entry;
    let label = e
        .workspace_label
        .as_deref()
        .filter(|s| !s.is_empty())
        .unwrap_or(entry_key);
    let status = if enriched.agent_status.is_empty() {
        enriched.live_status.as_str()
    } else {
        enriched.agent_status.as_str()
    };
    println!(
        "{} {ANSI_BOLD}{label}{ANSI_RESET}  {}[{status}]{ANSI_RESET}",
        state_icon(status),
        status_color(status)
    );
    if e.repo_name.as_deref().is_some_and(|s| !s.is_empty())
        || e.branch.as_deref().is_some_and(|s| !s.is_empty())
    {
        println!(
            "{ANSI_DIM}{} :: {}{ANSI_RESET}",
            e.repo_name.as_deref().unwrap_or(""),
            e.branch.as_deref().unwrap_or("")
        );
    }
    if !e.summary.is_empty() {
        println!(
            "\n{ANSI_BOLD}Summary:{ANSI_RESET} {}",
            flatten_text(&e.summary, 4000)
        );
    }

    println!("\n{ANSI_BOLD}Links ({}):{ANSI_RESET}", e.links.len());
    if e.links.is_empty() {
        println!("  {ANSI_DIM}(none){ANSI_RESET}");
    }
    for link in &e.links {
        let is_selected = !selected_url.is_empty() && link.url == selected_url;
        let marker = if is_selected { "▶ " } else { "  " };
        let tag = link
            .link_ref
            .as_deref()
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| link.kind.as_str());
        let kc = link_tag_color(link);
        let flat_title = flatten_text(&link.title, 4000);
        let title = if flat_title.is_empty() {
            String::new()
        } else if is_selected {
            format!(" — {ANSI_BOLD}{flat_title}{ANSI_RESET}")
        } else {
            format!(" — {flat_title}")
        };
        println!("{marker}{kc}[{tag}]{ANSI_RESET}{title}");
        let pr = pr_status_display(link);
        if !pr.is_empty() {
            println!("    {pr}");
        }
        println!("    {}", link.url);
    }

    let note = note_text_for(e);
    let note = note.trim();
    if !note.is_empty() {
        println!("\n{ANSI_BOLD}Note:{ANSI_RESET}");
        for line in note.lines().take(25) {
            println!("  {line}");
        }
    }

    let checkout = e.checkout_path.as_deref().filter(|s| !s.is_empty());
    if let Some(ws_id) = enriched.workspace_id.as_deref().filter(|s| !s.is_empty()) {
        let agents = list_live_agents();
        let agent = agents.iter().find(|a| {
            a.workspace_id.as_deref() == Some(ws_id)
                || checkout.is_some_and(|cp| {
                    a.cwd
                        .as_deref()
                        .filter(|s| !s.is_empty())
                        .is_some_and(|ac| realpath_str(ac) == realpath_str(cp))
                })
        });
        if let Some(pane_id) = agent.and_then(|a| a.pane_id.as_deref()) {
            let hb = herdr_bin();
            if let Some(out) = run_cmd(
                &hb,
                &[
                    "agent",
                    "read",
                    pane_id,
                    "--source",
                    "recent-unwrapped",
                    "--lines",
                    "15",
                ],
                None,
                3,
            ) && out.success()
                && !out.stdout.trim().is_empty()
            {
                println!("\n{ANSI_BOLD}Agent tail ({pane_id}):{ANSI_RESET}");
                let tail: Vec<&str> = out.stdout.trim().lines().collect();
                let start = tail.len().saturating_sub(12);
                for line in &tail[start..] {
                    println!("  {ANSI_DIM}{line}{ANSI_RESET}");
                }
            }
        }
    } else if let Some(cp) = checkout
        && Path::new(cp).is_dir()
        && let Some(log) = run_cmd("git", &["-C", cp, "log", "-n", "3", "--oneline"], None, 2)
        && log.success()
        && !log.stdout.trim().is_empty()
    {
        println!("\n{ANSI_BOLD}Recent commits:{ANSI_RESET}");
        for line in log.stdout.trim().lines() {
            println!("  {ANSI_DIM}{line}{ANSI_RESET}");
        }
    }
}

enum PromptErr {
    Interrupted,
    Value(String),
}

fn prompt_line(label: &str, default: &str) -> Result<String, PromptErr> {
    if !default.is_empty()
        && io::stdin().is_terminal()
        && let Ok(mut rl) = rustyline::DefaultEditor::new()
    {
        return match rl.readline_with_initial(&format!("{label}: "), (default, "")) {
            Ok(line) => Ok(line.trim().to_string()),
            Err(ReadlineError::Interrupted | ReadlineError::Eof) => Err(PromptErr::Interrupted),
            Err(e) => Err(PromptErr::Value(e.to_string())),
        };
    }
    let prompt = if default.is_empty() {
        format!("{label}: ")
    } else {
        format!("{label} [{default}]: ")
    };
    print!("{prompt}");
    let _ = io::stdout().flush();
    let mut line = String::new();
    match io::stdin().lock().read_line(&mut line) {
        Ok(0) => Err(PromptErr::Interrupted),
        Ok(_) => {
            let trimmed = line.trim();
            if trimmed.is_empty() {
                Ok(default.to_string())
            } else {
                Ok(trimmed.to_string())
            }
        }
        Err(_) => Err(PromptErr::Interrupted),
    }
}

fn prompt_url(default: &str, base_dir: Option<&str>) -> Result<Option<ParsedUrl>, PromptErr> {
    let mut cur_default = default.to_string();
    loop {
        let raw = prompt_line("URL (empty to cancel)", &cur_default)?;
        if raw.is_empty() {
            return Ok(None);
        }
        match normalize_url(&raw, base_dir) {
            Ok(parsed) => return Ok(Some(parsed)),
            Err(err) => {
                println!("  {err}");
                cur_default = raw;
            }
        }
    }
}

fn prompt_kind(default: LinkKind) -> Result<LinkKind, PromptErr> {
    let label = format!("Kind ({})", LinkKind::all_names_joined("/"));
    loop {
        let raw = prompt_line(&label, default.as_str())?;
        let candidate = if raw.is_empty() {
            default.as_str()
        } else {
            raw.as_str()
        };
        if let Ok(kind) = LinkKind::from_str(candidate) {
            return Ok(kind);
        }
        println!("  invalid kind '{candidate}'");
    }
}

fn pause(message: &str) -> Result<(), PromptErr> {
    println!("{message}");
    print!("Press Enter to continue...");
    let _ = io::stdout().flush();
    let mut line = String::new();
    match io::stdin().lock().read_line(&mut line) {
        Ok(0) | Err(_) => Err(PromptErr::Interrupted),
        Ok(_) => Ok(()),
    }
}

fn picker_ctx<'a>(entry_key: &str, state: &'a PickerState) -> Option<&'a TargetContext> {
    state
        .current_ctx
        .as_ref()
        .filter(|ctx| ctx.entry_key == entry_key)
}

fn selected_link(entry_key: &str, action_type: &str, url: &str) -> Result<Option<(Entry, Link)>, PromptErr> {
    let entry = if !entry_key.is_empty() && action_type == "link" && !url.is_empty() {
        load_entry(entry_key, None)
    } else {
        None
    };
    let item = entry
        .as_ref()
        .and_then(|e| e.links.iter().find(|x| x.url == url))
        .cloned();
    match (entry, item) {
        (Some(entry), Some(item)) => Ok(Some((entry, item))),
        _ => {
            pause("Select a link row first.")?;
            Ok(None)
        }
    }
}

fn picker_add_link(
    mut entry_key: String,
    mut ws_id: String,
    state: &PickerState,
    query: &str,
    config: &AppConfig,
) -> Result<(), PromptErr> {
    if entry_key.is_empty() {
        entry_key = state.current_key.clone().unwrap_or_default();
        ws_id = state.current_ws.clone().unwrap_or_default();
    }
    let ctx = picker_ctx(&entry_key, state);
    let entry = if entry_key.is_empty() {
        None
    } else {
        load_entry_strict(&entry_key, ctx).map_err(PromptErr::Value)?
    };
    let Some(entry) = entry else {
        pause("No workspace entry to add a link to.")?;
        return Ok(());
    };
    let label = entry
        .workspace_label
        .as_deref()
        .filter(|s| !s.is_empty())
        .unwrap_or(&entry_key);
    println!("Add link to {label}");
    let prefill = if query.contains("://") {
        query.trim()
    } else {
        ""
    };
    let Some(parsed) = prompt_url(prefill, entry.checkout_path.as_deref())? else {
        println!("Cancelled.");
        return Ok(());
    };
    let title = prompt_line("Title (optional)", "")?;
    let kind = prompt_kind(parsed.kind)?;
    let saved_entry = {
        let _guard = lock_entry(&entry_key).map_err(PromptErr::Value)?;
        let mut entry = load_entry_strict(&entry_key, ctx)
            .map_err(PromptErr::Value)?
            .ok_or_else(|| PromptErr::Value(format!("entry not found: {entry_key}")))?;
        let item_url = upsert_link(
            &mut entry,
            &parsed,
            Some(kind),
            Some(&title),
            Some("user"),
        )
        .0
        .url
        .clone();
        if let Some(idx) = entry.links.iter().position(|l| l.url == item_url) {
            record_pr_state(&mut entry, idx, config);
        }
        save_entry(&mut entry).map_err(PromptErr::Value)?;
        entry
    };
    push_metadata(&saved_entry, (!ws_id.is_empty()).then_some(ws_id.as_str()));
    Ok(())
}

fn picker_edit_link(
    entry_key: &str,
    action_type: &str,
    url: &str,
    ws_id: &str,
    config: &AppConfig,
) -> Result<(), PromptErr> {
    let Some((entry, item)) = selected_link(entry_key, action_type, url)? else {
        return Ok(());
    };
    let label = entry
        .workspace_label
        .as_deref()
        .filter(|s| !s.is_empty())
        .unwrap_or(entry_key);
    println!("Edit link in {label}");
    let Some(parsed) = prompt_url(&item.url, entry.checkout_path.as_deref())? else {
        println!("Cancelled.");
        return Ok(());
    };
    let title = prompt_line("Title", &item.title)?;
    let kind = prompt_kind(item.kind)?;
    let saved_entry = {
        let _guard = lock_entry(entry_key).map_err(PromptErr::Value)?;
        let mut entry = load_entry_strict(entry_key, None)
            .map_err(PromptErr::Value)?
            .ok_or_else(|| PromptErr::Value(format!("entry not found: {entry_key}")))?;
        let idx = edit_link(
            &mut entry,
            url,
            Some(&parsed),
            Some(kind),
            Some(&title),
            None,
        )
        .map_err(PromptErr::Value)?;
        if entry.links[idx].kind == LinkKind::Pr && entry.links[idx].pr_state.is_none() {
            record_pr_state(&mut entry, idx, config);
        }
        save_entry(&mut entry).map_err(PromptErr::Value)?;
        entry
    };
    push_metadata(&saved_entry, (!ws_id.is_empty()).then_some(ws_id));
    Ok(())
}

fn picker_delete_link(
    entry_key: &str,
    action_type: &str,
    url: &str,
    ws_id: &str,
) -> Result<(), PromptErr> {
    let Some((entry, item)) = selected_link(entry_key, action_type, url)? else {
        return Ok(());
    };
    let tag = item
        .link_ref
        .as_deref()
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| item.kind.as_str());
    let title = if item.title.is_empty() {
        String::new()
    } else {
        format!(" {}", item.title)
    };
    let label = entry
        .workspace_label
        .as_deref()
        .filter(|s| !s.is_empty())
        .unwrap_or(entry_key);
    println!("Delete link from {label}:\n  [{tag}]{title}\n  {url}");
    let answer = prompt_line("Delete this link? [y/N]", "")?.to_lowercase();
    if answer != "y" && answer != "yes" {
        println!("Cancelled.");
        return Ok(());
    }
    let saved_entry = {
        let _guard = lock_entry(entry_key).map_err(PromptErr::Value)?;
        let mut entry = load_entry_strict(entry_key, None)
            .map_err(PromptErr::Value)?
            .ok_or_else(|| PromptErr::Value(format!("entry not found: {entry_key}")))?;
        if remove_link_from_entry(&mut entry, url, None) > 0 {
            save_entry(&mut entry).map_err(PromptErr::Value)?;
        }
        entry
    };
    push_metadata(&saved_entry, (!ws_id.is_empty()).then_some(ws_id));
    Ok(())
}

fn parse_selected_rows(selected_file: Option<&str>, fallback: &[&str]) -> Vec<Vec<String>> {
    let mut rows = Vec::new();
    if let Some(sf) = selected_file.filter(|s| !s.is_empty())
        && let Ok(content) = fs::read_to_string(sf)
    {
        for line in content.lines() {
            if line.is_empty() {
                continue;
            }
            let mut cols: Vec<String> = line.split('\t').take(6).map(str::to_string).collect();
            cols.resize(6, String::new());
            rows.push(cols);
        }
    }
    if rows.is_empty() {
        let mut cols: Vec<String> = fallback.iter().take(6).map(|s| (*s).to_string()).collect();
        cols.resize(6, String::new());
        rows.push(cols);
    }
    rows
}

fn selected_link_targets(rows: &[Vec<String>]) -> Vec<(String, String, String)> {
    let mut targets = Vec::new();
    let mut seen = HashSet::new();
    for row in rows {
        let entry_key = row.first().map(String::as_str).unwrap_or("");
        let action_type = row.get(1).map(String::as_str).unwrap_or("");
        let url = row.get(2).map(String::as_str).unwrap_or("");
        let ws_id = row.get(3).map(String::as_str).unwrap_or("");
        if !entry_key.is_empty() && action_type == "link" && !url.is_empty() {
            let dedup_key = (entry_key.to_string(), url.to_string());
            if seen.insert(dedup_key) {
                targets.push((entry_key.to_string(), url.to_string(), ws_id.to_string()));
            }
        }
    }
    targets
}

fn group_targets_by_entry(
    targets: &[(String, String, String)],
) -> BTreeMap<String, (String, Vec<String>)> {
    let mut grouped: BTreeMap<String, (String, Vec<String>)> = BTreeMap::new();
    for (entry_key, url, ws_id) in targets {
        let bucket = grouped
            .entry(entry_key.clone())
            .or_insert_with(|| (ws_id.clone(), Vec::new()));
        if bucket.0.is_empty() && !ws_id.is_empty() {
            bucket.0 = ws_id.clone();
        }
        bucket.1.push(url.clone());
    }
    grouped
}

fn prompt_optional_kind() -> Result<Option<LinkKind>, PromptErr> {
    let label = format!("Kind ({}, empty to keep)", LinkKind::all_names_joined("/"));
    loop {
        let raw = prompt_line(&label, "")?;
        if raw.is_empty() {
            return Ok(None);
        }
        if let Ok(kind) = LinkKind::from_str(&raw) {
            return Ok(Some(kind));
        }
        println!("  invalid kind '{raw}'");
    }
}

fn print_selected_summary(targets: &[(String, String, String)], include_url: bool) {
    let grouped = group_targets_by_entry(targets);
    for (entry_key, (_ws_id, urls)) in &grouped {
        let entry = load_entry(entry_key, None);
        let label = entry
            .as_ref()
            .and_then(|e| e.workspace_label.as_deref())
            .filter(|s| !s.is_empty())
            .unwrap_or(entry_key.as_str());
        for url in urls {
            let Some(item) = entry
                .as_ref()
                .and_then(|e| e.links.iter().find(|x| &x.url == url))
            else {
                continue;
            };
            let tag = item
                .link_ref
                .as_deref()
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| item.kind.as_str());
            let flat_title = flatten_text(&item.title, 4000);
            let title = if flat_title.is_empty() {
                String::new()
            } else {
                format!(" {flat_title}")
            };
            if include_url {
                println!("  [{tag}]{title} ({label})\n    {url}");
            } else {
                println!("  [{tag}]{title} ({label})");
            }
        }
    }
}

fn picker_bulk_edit_links(
    targets: &[(String, String, String)],
    config: &AppConfig,
) -> Result<(), PromptErr> {
    println!("Bulk edit {} selected link(s):", targets.len());
    print_selected_summary(targets, false);
    let kind = prompt_optional_kind()?;
    let raw_title = prompt_line("Title (empty to keep)", "")?;
    let title = (!raw_title.is_empty()).then_some(raw_title.as_str());
    if kind.is_none() && title.is_none() {
        println!("Cancelled.");
        return Ok(());
    }
    let grouped = group_targets_by_entry(targets);
    for (entry_key, (ws_id, urls)) in &grouped {
        let saved_entry = {
            let _guard = lock_entry(entry_key).map_err(PromptErr::Value)?;
            let Some(mut entry) = load_entry_strict(entry_key, None).map_err(PromptErr::Value)?
            else {
                continue;
            };
            let updated = edit_links_bulk(&mut entry, urls, kind, title, None);
            for idx in &updated {
                if entry.links[*idx].kind == LinkKind::Pr && entry.links[*idx].pr_state.is_none() {
                    record_pr_state(&mut entry, *idx, config);
                }
            }
            if !updated.is_empty() {
                save_entry(&mut entry).map_err(PromptErr::Value)?;
            }
            entry
        };
        push_metadata(&saved_entry, (!ws_id.is_empty()).then_some(ws_id.as_str()));
    }
    Ok(())
}

fn picker_bulk_delete_links(targets: &[(String, String, String)]) -> Result<(), PromptErr> {
    println!("Delete {} selected link(s):", targets.len());
    print_selected_summary(targets, true);
    let prompt = format!("Delete these {} links? [y/N]", targets.len());
    let answer = prompt_line(&prompt, "")?.to_lowercase();
    if answer != "y" && answer != "yes" {
        println!("Cancelled.");
        return Ok(());
    }
    let grouped = group_targets_by_entry(targets);
    for (entry_key, (ws_id, urls)) in &grouped {
        let saved_entry = {
            let _guard = lock_entry(entry_key).map_err(PromptErr::Value)?;
            let Some(mut entry) = load_entry_strict(entry_key, None).map_err(PromptErr::Value)?
            else {
                continue;
            };
            if remove_links_from_entry(&mut entry, urls, None) > 0 {
                save_entry(&mut entry).map_err(PromptErr::Value)?;
            }
            entry
        };
        push_metadata(&saved_entry, (!ws_id.is_empty()).then_some(ws_id.as_str()));
    }
    Ok(())
}

fn run_interactive<F: FnOnce() -> Result<(), PromptErr>>(f: F) {
    match f() {
        Ok(()) => {}
        Err(PromptErr::Interrupted) => println!("\nCancelled."),
        Err(PromptErr::Value(msg)) => {
            let _ = pause(&format!("herdr-attachments: {msg}"));
        }
    }
}

pub fn perform_picker_action(
    action: &str,
    fields: &[&str],
    state_file: Option<&str>,
    query: &str,
    selected_file: Option<&str>,
    config: &AppConfig,
) {
    let f = |idx: usize| fields.get(idx).copied().unwrap_or("");
    let entry_key = f(0);
    let action_type = f(1);
    let url = f(2);
    let ws_id = f(3);
    let checkout = f(4);
    let live_status = f(5);

    match action {
        "add-link" => {
            let state = load_picker_state(state_file);
            run_interactive(|| {
                picker_add_link(
                    entry_key.to_string(),
                    ws_id.to_string(),
                    &state,
                    query,
                    config,
                )
            });
        }
        "edit-link" => {
            let targets = selected_link_targets(&parse_selected_rows(selected_file, fields));
            if targets.len() > 1 {
                run_interactive(|| picker_bulk_edit_links(&targets, config));
            } else {
                run_interactive(|| picker_edit_link(entry_key, action_type, url, ws_id, config));
            }
        }
        "delete-link" => {
            let targets = selected_link_targets(&parse_selected_rows(selected_file, fields));
            if targets.len() > 1 {
                run_interactive(|| picker_bulk_delete_links(&targets));
            } else {
                run_interactive(|| picker_delete_link(entry_key, action_type, url, ws_id));
            }
        }
        "move-up" | "move-down" => {
            if entry_key.is_empty() || action_type != "link" || url.is_empty() {
                return;
            }
            let direction = if action == "move-up" { -1 } else { 1 };
            let moved_entry = (|| -> Option<Entry> {
                let _guard = lock_entry(entry_key).ok()?;
                let mut entry = load_entry_strict(entry_key, None).ok()??;
                if move_link_in_entry(&mut entry, url, direction) {
                    save_entry(&mut entry).ok()?;
                    Some(entry)
                } else {
                    None
                }
            })();
            if let Some(entry) = moved_entry {
                push_metadata(&entry, (!ws_id.is_empty()).then_some(ws_id));
            }
        }
        "edit-note" => {
            if entry_key.is_empty() {
                return;
            }
            let np = note_path(entry_key);
            let _ = fs::create_dir_all(notes_dir());
            if !np.exists() {
                let entry = load_entry(entry_key, None);
                let title = entry
                    .as_ref()
                    .and_then(|e| e.workspace_label.as_deref())
                    .filter(|s| !s.is_empty())
                    .unwrap_or(entry_key);
                let _ = fs::write(&np, format!("# {title}\n\n"));
            }
            let editor = env::var("EDITOR")
                .ok()
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| "vi".to_string());
            let _ = Command::new(editor).arg(&np).status();
            let state = load_picker_state(state_file);
            if let Ok(_guard) = lock_entry(entry_key)
                && let Ok(Some(mut entry)) =
                    load_entry_strict(entry_key, picker_ctx(entry_key, &state))
            {
                entry.note_file = Some(np.to_string_lossy().into_owned());
                if save_entry(&mut entry).is_ok() {
                    push_metadata(&entry, (!ws_id.is_empty()).then_some(ws_id));
                }
            }
        }
        "copy-url" => copy_url(url),
        "open-url" => open_url(url),
        "default" => {
            let mode = load_picker_state(state_file).mode;
            if mode == PickerMode::Current {
                if action_type == "link" && !url.is_empty() {
                    open_url(url);
                } else if !entry_key.is_empty() {
                    perform_picker_action("edit-note", fields, state_file, "", None, config);
                }
                return;
            }
            let hb = herdr_bin();
            if live_status == "open" && !ws_id.is_empty() {
                let _ = Command::new(&hb)
                    .args(["workspace", "focus", ws_id])
                    .status();
            } else if live_status == "closed_worktree"
                && !checkout.is_empty()
                && Path::new(checkout).is_dir()
            {
                let _ = Command::new(&hb)
                    .args(["worktree", "open", "--path", checkout, "--focus"])
                    .status();
            } else if !url.is_empty() {
                open_url(url);
            }
        }
        _ => {}
    }
}

fn resolve_picker_context(
    workspace_arg: Option<&str>,
    cwd_arg: Option<&str>,
) -> Result<TargetContext, String> {
    let workspaces = list_live_workspaces();
    if workspace_arg.is_some()
        || cwd_arg.is_some()
        || env::var("HERDR_WORKSPACE_ID")
            .ok()
            .is_some_and(|v| !v.is_empty())
    {
        return resolve_target_with_workspaces(workspace_arg, cwd_arg, &workspaces);
    }
    if let Some(focused) = workspaces.iter().find(|w| w.focused) {
        return Ok(context_from_workspace(focused));
    }
    resolve_target_with_workspaces(None, None, &workspaces)
}

fn shell_quote(s: &str) -> String {
    if !s.is_empty()
        && s.bytes().all(|b| {
            b.is_ascii_alphanumeric()
                || matches!(
                    b,
                    b'_' | b'@' | b'%' | b'+' | b'=' | b':' | b',' | b'.' | b'/' | b'-'
                )
        })
    {
        return s.to_string();
    }
    format!("'{}'", s.replace('\'', "'\"'\"'"))
}

pub fn cmd_picker(
    workspace_arg: Option<&str>,
    cwd_arg: Option<&str>,
    mode: PickerMode,
    config: &AppConfig,
) -> Result<(), String> {
    let ctx = resolve_picker_context(workspace_arg, cwd_arg)?;
    if mode == PickerMode::All {
        let _ = sync_all_workspaces(false, config);
    }
    if mode != PickerMode::All || ctx.workspace_id.as_deref().is_none_or(str::is_empty) {
        let _ = sync_entry(&ctx, false, config);
    }

    let self_bin = shell_quote(
        &env::current_exe()
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_else(|_| "herdr-attachments".to_string()),
    );

    let work_dir = Builder::new()
        .prefix("herdr-attachments-picker-")
        .tempdir()
        .map_err(|e| format!("failed to create temp dir: {e}"))?;
    let state_file = work_dir.path().join("state.json");
    let lines_file = work_dir.path().join("lines.txt");
    let header_file = work_dir.path().join("header.txt");
    let state = PickerState {
        mode,
        archived: false,
        current_key: Some(ctx.entry_key.clone()),
        current_ws: Some(ctx.workspace_id.clone().unwrap_or_default()),
        current_ctx: Some(ctx),
    };
    let state_json = serde_json::to_string(&state)
        .map_err(|e| format!("failed to serialize picker state: {e}"))?;
    fs::write(&state_file, state_json)
        .map_err(|e| format!("failed to write picker state: {e}"))?;

    let sf = shell_quote(&state_file.to_string_lossy());
    let lf = shell_quote(&lines_file.to_string_lossy());
    let hf = shell_quote(&header_file.to_string_lossy());

    let toggle =
        format!("{self_bin} picker-toggle --state-file {sf} --lines-file {lf} --header-file {hf}");
    let reload_lines = format!("reload({self_bin} picker-lines --state-file {sf})");
    let reload_lines_sync = format!("reload-sync({self_bin} picker-lines --state-file {sf})");
    let fields = "{1} {2} {3} {4} {5} {6}";

    let action_bind = |key: &str, action: &str, extra: &str| {
        format!(
            "--bind={key}:execute({self_bin} picker-action --state-file {sf}{extra} {action} {fields})+{reload_lines}"
        )
    };
    let silent_move_bind = |key: &str, action: &str| {
        format!(
            "--bind={key}:track-current+execute-silent({self_bin} picker-action --state-file {sf} {action} {fields})+{reload_lines_sync}"
        )
    };

    let lines = render_picker_lines(&state);
    let header = render_picker_header(&state);
    let fzf_args = vec![
        "--ansi".to_string(),
        "--no-hscroll".to_string(),
        "--multi".to_string(),
        "--highlight-line".to_string(),
        "--wrap-sign=".to_string(),
        "--preview-wrap-sign=".to_string(),
        "--pointer=▌".to_string(),
        "--marker=✓".to_string(),
        "--info=inline-right".to_string(),
        "--padding=0,1".to_string(),
        "--height=100%".to_string(),
        "--layout=reverse".to_string(),
        "--border=none".to_string(),
        "--delimiter=\t".to_string(),
        "--id-nth=1,2,3".to_string(),
        "--with-nth=7..".to_string(),
        format!("--header={header}"),
        format!("--preview={self_bin} preview {{1}} {{3}}"),
        "--preview-window=right:55%:wrap-word:border-left".to_string(),
        "--expect=ctrl-o,ctrl-y".to_string(),
        "--bind=btab:toggle+down".to_string(),
        format!(
            "--bind=tab:execute-silent({toggle} mode)+reload(cat {lf})+transform-header(cat {hf})"
        ),
        format!(
            "--bind=ctrl-h:execute-silent({toggle} archived)+reload(cat {lf})+transform-header(cat {hf})"
        ),
        format!(
            "--bind=ctrl-r:execute-silent({self_bin} sync --force --state-file {sf})+{reload_lines}"
        ),
        action_bind("ctrl-e", "edit-note", ""),
        action_bind("ctrl-a", "add-link", " --query={q}"),
        action_bind("ctrl-l", "edit-link", " --selected-file {+f}"),
        action_bind("ctrl-d", "delete-link", " --selected-file {+f}"),
        silent_move_bind("shift-up", "move-up"),
        silent_move_bind("shift-down", "move-down"),
        silent_move_bind("shift-left", "move-up"),
        silent_move_bind("shift-right", "move-down"),
    ];

    let mut child = Command::new("fzf")
        .args(&fzf_args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .spawn()
        .map_err(|e| format!("failed to launch fzf: {e}"))?;

    if let Some(mut stdin) = child.stdin.take()
        && !lines.is_empty()
    {
        let input = format!("{}\n", lines.join("\n"));
        let _ = stdin.write_all(input.as_bytes());
    }

    let output = child
        .wait_with_output()
        .map_err(|e| format!("failed waiting for fzf: {e}"))?;
    if !output.status.success() {
        return Ok(());
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    if stdout.trim().is_empty() {
        return Ok(());
    }
    let out_lines: Vec<&str> = stdout.lines().collect();
    let pressed_key = out_lines.first().copied().unwrap_or("");
    let selected_lines: Vec<&str> = out_lines
        .iter()
        .skip(1)
        .copied()
        .filter(|l| !l.is_empty())
        .collect();
    let Some(first_selected) = selected_lines.first() else {
        return Ok(());
    };
    let sf_raw = state_file.to_string_lossy();
    let sf_str = Some(sf_raw.as_ref());
    match pressed_key {
        "ctrl-o" => {
            let mut seen = HashSet::new();
            for line in &selected_lines {
                let parts: Vec<&str> = line.split('\t').collect();
                let url = parts.get(2).copied().unwrap_or("");
                if !url.is_empty() && seen.insert(url) {
                    open_url(url);
                }
            }
        }
        "ctrl-y" => {
            let mut urls = Vec::new();
            let mut seen = HashSet::new();
            for line in &selected_lines {
                let parts: Vec<&str> = line.split('\t').collect();
                let url = parts.get(2).copied().unwrap_or("");
                if !url.is_empty() && seen.insert(url) {
                    urls.push(url);
                }
            }
            if !urls.is_empty() {
                copy_url(&urls.join("\n"));
            }
        }
        _ => {
            let selected: Vec<&str> = first_selected.split('\t').collect();
            perform_picker_action("default", &selected, sf_str, "", None, config);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_and_group_selected_rows_deduplicates_links() {
        let dir = Builder::new().tempdir().unwrap();
        let file = dir.path().join("selected.tsv");
        fs::write(
            &file,
            [
                "ws__a\tlink\thttps://example.com/1\tw1\t\topen\tOne",
                "ws__a\tnote\t\tw1\t\topen\tNote",
                "ws__a\tlink\thttps://example.com/1\tw1\t\topen\tOne dup",
                "ws__b\tlink\thttps://example.com/2\tw2\t\topen\tTwo",
            ]
            .join("\n"),
        )
        .unwrap();
        let rows = parse_selected_rows(Some(file.to_str().unwrap()), &[]);
        let targets = selected_link_targets(&rows);
        assert_eq!(targets.len(), 2);
        let grouped = group_targets_by_entry(&targets);
        assert_eq!(
            grouped.get("ws__a"),
            Some(&("w1".to_string(), vec!["https://example.com/1".to_string()]))
        );
        assert_eq!(
            grouped.get("ws__b"),
            Some(&("w2".to_string(), vec!["https://example.com/2".to_string()]))
        );
    }

    #[test]
    fn flatten_text_collapses_newlines_and_whitespace() {
        assert_eq!(flatten_text("Line one\n  Line\ttwo\r\n", 4000), "Line one Line two");
    }
}
