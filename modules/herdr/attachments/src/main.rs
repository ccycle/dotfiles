mod config;
mod git_ws;
mod model;
mod note_format;
mod picker;
mod plugin;
mod proc_util;
mod reply;
mod store;
mod sync;
mod url_norm;

use std::env;
use std::fs;
use std::process::{Command, ExitCode};

use clap::{Args, Parser, Subcommand};
use serde_json::json;

use crate::config::AppConfig;
use crate::git_ws::{
    enrich_entry, index_workspaces, list_live_workspaces, load_all_entries, resolve_target,
    resolve_target_with_workspaces,
};
use crate::model::{EnrichedEntry, LinkKind, PickerMode, PickerState, ToggleField};
use crate::picker::{
    cmd_picker, cmd_picker_header, cmd_picker_lines, cmd_picker_toggle, cmd_preview,
    linked_md_body, perform_picker_action,
};
use crate::plugin::{PluginEvent, cmd_plugin_event, cmd_plugin_open_link, cmd_plugin_open_picker};
use crate::store::{
    load_entry_strict, lock_entry, note_path, note_text_for, notes_dir, save_entry,
};
use crate::sync::{notify_sync, push_metadata, record_pr_state, sync_all_workspaces, sync_entry};
use crate::url_norm::{edit_link, normalize_url, remove_link_from_entry, upsert_link};

#[derive(Parser)]
#[command(
    name = "herdr-attachments",
    about = "Keep a summary, links, and a note per Herdr workspace or git worktree"
)]
struct Cli {
    #[command(subcommand)]
    command: Commands,
}

#[derive(Args)]
struct TargetFlags {
    #[arg(
        long,
        help = "Target workspace by ID or label [default: $HERDR_WORKSPACE_ID, else the current directory]"
    )]
    workspace: Option<String>,
    #[arg(
        long,
        help = "Target the git worktree or directory at this path instead of $HERDR_WORKSPACE_ID; ignored with --workspace"
    )]
    cwd: Option<String>,
}

#[derive(Subcommand)]
enum Commands {
    #[command(about = "Set the one-line goal of the workspace")]
    SetSummary {
        #[command(flatten)]
        target: TargetFlags,
        #[arg(long, help = "Print the updated entry as JSON")]
        json: bool,
        #[arg(required = true, allow_hyphen_values = true, help = "Summary text; multiple words are joined with spaces and replace the previous summary")]
        text: Vec<String>,
    },
    #[command(about = "Attach a link to the workspace", long_about = "Attach a link to the workspace. Adding an already attached URL updates it instead: the kind changes only if --kind is given, the title only if --title is non-empty.")]
    Add {
        #[command(flatten)]
        target: TargetFlags,
        #[arg(help = "http, https, herdr, obsidian, or file URL, or the path of an existing file")]
        url: String,
        #[arg(long, value_enum, help = "Link kind. If omitted, a new link gets a kind inferred from the URL: pr and issue only from GitHub/Forgejo PR and issue URLs and Linear issue URLs, so other tracker URLs become ref")]
        kind: Option<LinkKind>,
        #[arg(long, default_value = "", help = "Short title shown next to the link")]
        title: String,
        #[arg(long = "added-by", default_value = "agent", help = "Who added the link; recorded only when the link is new")]
        added_by: String,
        #[arg(long, help = "Print the result as JSON")]
        json: bool,
    },
    #[command(about = "Detach a link from the workspace")]
    Remove {
        #[command(flatten)]
        target: TargetFlags,
        #[arg(help = "URL of the link to remove, as printed by show")]
        url: String,
        #[arg(long, help = "Print the result as JSON")]
        json: bool,
    },
    #[command(about = "Change the URL, title, or kind of an attached link", long_about = "Change the URL, title, or kind of an attached link. Options that are omitted keep their value; a new URL that is already attached merges the edit into that link.")]
    Edit {
        #[command(flatten)]
        target: TargetFlags,
        #[arg(help = "URL of the link to edit, as printed by show")]
        old_url: String,
        #[arg(long, help = "New URL or existing file path")]
        url: Option<String>,
        #[arg(long, help = "New title; an empty string clears it")]
        title: Option<String>,
        #[arg(long, value_enum, help = "New link kind")]
        kind: Option<LinkKind>,
        #[arg(long, help = "Print the result as JSON")]
        json: bool,
    },
    #[command(about = "Write or edit the workspace note", long_about = "Write or edit the workspace note, a Markdown file, and print its path. Without --append the text OVERWRITES the whole note.")]
    Note {
        #[command(flatten)]
        target: TargetFlags,
        #[arg(long, help = "Add the text as a new paragraph instead of overwriting the note")]
        append: bool,
        #[arg(long, help = "Open the note in $EDITOR (default vi); TEXT and --append are ignored")]
        edit: bool,
        #[arg(long, help = "Print the note format `note <text>` enforces")]
        template: bool,
        #[arg(allow_hyphen_values = true, help = "Note text, words joined with spaces; required unless --edit is set; without --append it must match --template")]
        text: Vec<String>,
    },
    #[command(about = "Refresh the PR states of attached links and the sidebar badges")]
    Sync {
        #[command(flatten)]
        target: TargetFlags,
        #[arg(long, help = "Sync every open workspace instead of one target")]
        all: bool,
        #[arg(long, help = "Query PR states even if synced within sync.ttl_seconds")]
        force: bool,
        #[arg(long, help = "Show the result as a Herdr notification")]
        notify: bool,
        #[arg(long, help = "Print the result as JSON")]
        json: bool,
        #[arg(long = "state-file", hide = true)]
        state_file: Option<String>,
    },
    #[command(about = "Print the summary, links, and note of the workspace")]
    Show {
        #[command(flatten)]
        target: TargetFlags,
        #[arg(long, help = "Print the entry as JSON")]
        json: bool,
    },
    #[command(about = "Search all workspaces by label, branch, repo, summary, note, or link", long_about = "Search all workspaces by label, branch, repo, summary, note, or link (URL, PR/issue number such as PR#12, title, kind, and linked Markdown files). Matching is a case-insensitive substring.")]
    Find {
        #[arg(allow_hyphen_values = true, help = "Search text; omit to list every workspace")]
        query: Vec<String>,
        #[arg(long, help = "Include workspaces whose worktree was removed")]
        archived: bool,
        #[arg(long, help = "Print the matches as JSON")]
        json: bool,
    },
    #[command(about = "Send stdin as a prompt to the agent of the one open workspace that has this link", long_about = "Send stdin as a prompt to the agent of the one open workspace that has this link. The URL matches a link after normalization (fragments and PR sub-tabs dropped), never as a substring. Exits non-zero and lists the candidates when no or several open workspaces match, and refuses an agent that is not idle or done.")]
    Reply {
        #[arg(help = "URL of a link attached to the workspace")]
        url: String,
        #[arg(long, value_name = "SECONDS", help = "After sending, wait up to SECONDS for the agent to finish and print its latest output")]
        wait: Option<u64>,
    },
    #[command(about = "Browse and act on attached links in an interactive fzf picker")]
    Picker {
        #[command(flatten)]
        target: TargetFlags,
        #[arg(long, value_enum, help = "Show the current workspace or all of them [default: picker.default_mode from the config]")]
        mode: Option<PickerMode>,
    },
    #[command(hide = true)]
    PluginEvent {
        #[arg(value_enum)]
        event: PluginEvent,
    },
    #[command(hide = true)]
    PluginOpenPicker {
        #[arg(value_enum)]
        mode: PickerMode,
    },
    #[command(hide = true)]
    PluginOpenLink,
    #[command(hide = true)]
    PickerLines {
        #[arg(long = "state-file")]
        state_file: String,
    },
    #[command(hide = true)]
    PickerHeader {
        #[arg(long = "state-file")]
        state_file: String,
    },
    #[command(hide = true)]
    PickerToggle {
        #[arg(long = "state-file")]
        state_file: String,
        #[arg(value_enum)]
        field: ToggleField,
        #[arg(long = "lines-file")]
        lines_file: Option<String>,
        #[arg(long = "header-file")]
        header_file: Option<String>,
    },
    #[command(hide = true)]
    Preview {
        #[arg(default_value = "")]
        entry_key: String,
        #[arg(default_value = "")]
        selected_url: String,
    },
    #[command(hide = true)]
    PickerAction {
        action: String,
        #[arg(default_value = "")]
        entry_key: String,
        #[arg(default_value = "")]
        action_type: String,
        #[arg(default_value = "")]
        url: String,
        #[arg(default_value = "")]
        ws_id: String,
        #[arg(default_value = "")]
        checkout: String,
        #[arg(default_value = "")]
        live_status: String,
        #[arg(long = "state-file")]
        state_file: Option<String>,
        #[arg(long, default_value = "", allow_hyphen_values = true)]
        query: String,
        #[arg(long = "selected-file")]
        selected_file: Option<String>,
    },
}

fn format_entry_human(enriched: &EnrichedEntry) -> String {
    let e = &enriched.entry;
    let mut lines = Vec::new();
    let label = e
        .workspace_label
        .as_deref()
        .filter(|s| !s.is_empty())
        .unwrap_or(&e.entry_key);
    let status = if !enriched.agent_status.is_empty() {
        enriched.agent_status.as_str()
    } else {
        enriched.live_status.as_str()
    };
    let mut header = format!("[{label}] ({status})");
    if let Some(branch) = e.branch.as_deref().filter(|s| !s.is_empty()) {
        header.push_str(&format!("  branch: {branch}"));
    }
    lines.push(header);
    if !e.summary.is_empty() {
        lines.push(format!("  summary: {}", e.summary));
    }
    for link in &e.links {
        let tag = link
            .link_ref
            .as_deref()
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| link.kind.as_str());
        let title = if link.title.is_empty() {
            String::new()
        } else {
            format!(" — {}", link.title)
        };
        lines.push(format!("  [{tag}] {}{title}", link.url));
    }
    let note = note_text_for(e);
    let note = note.trim();
    if !note.is_empty() {
        lines.push("  note:".to_string());
        for nl in note.lines().take(10) {
            lines.push(format!("    {nl}"));
        }
    }
    lines.join("\n")
}

fn entry_matches_query(enriched: &EnrichedEntry, query: &str) -> bool {
    let q = query.trim();
    if q.is_empty() {
        return true;
    }
    let q_lower = q.to_lowercase();
    let norm_q = if q.contains("://") {
        normalize_url(q, None).ok().map(|p| p.norm_url.to_lowercase())
    } else {
        None
    };

    let e = &enriched.entry;
    let mut haystacks = vec![
        e.workspace_label.clone().unwrap_or_default(),
        e.branch.clone().unwrap_or_default(),
        e.repo_name.clone().unwrap_or_default(),
        e.summary.clone(),
        note_text_for(e),
    ];
    for link in &e.links {
        if let Some(ref nq) = norm_q
            && link.norm_url.to_lowercase() == *nq
        {
            return true;
        }
        haystacks.push(link.url.clone());
        haystacks.push(link.norm_url.clone());
        haystacks.push(link.link_ref.clone().unwrap_or_default());
        haystacks.push(link.title.clone());
        haystacks.push(link.kind.as_str().to_string());
        haystacks.push(linked_md_body(&link.url, 4096));
    }
    haystacks.iter().any(|h| h.to_lowercase().contains(&q_lower))
}

fn run(cli: Cli) -> Result<(), String> {
    let config = AppConfig::load()?;
    match cli.command {
        Commands::SetSummary {
            target,
            json: as_json,
            text,
        } => {
            let ctx = resolve_target(target.workspace.as_deref(), target.cwd.as_deref())?;
            let summary = text.join(" ").trim().to_string();
            if summary.is_empty() {
                return Err("summary text must not be empty".to_string());
            }
            let entry = {
                let _guard = lock_entry(&ctx.entry_key)?;
                let mut entry = load_entry_strict(&ctx.entry_key, Some(&ctx))?
                    .ok_or_else(|| format!("entry not found: {}", ctx.entry_key))?;
                entry.summary = summary;
                save_entry(&mut entry)?;
                entry
            };
            push_metadata(&entry, ctx.workspace_id.as_deref());
            if as_json {
                println!(
                    "{}",
                    serde_json::to_string(&entry).map_err(|e| e.to_string())?
                );
            } else {
                println!("{}: summary updated", ctx.entry_key);
            }
        }
        Commands::Add {
            target,
            url,
            kind,
            title,
            added_by,
            json: as_json,
        } => {
            let ctx = resolve_target(target.workspace.as_deref(), target.cwd.as_deref())?;
            let parsed = normalize_url(&url, ctx.checkout_path.as_deref())?;
            let (entry, item, created) = {
                let _guard = lock_entry(&ctx.entry_key)?;
                let mut entry = load_entry_strict(&ctx.entry_key, Some(&ctx))?
                    .ok_or_else(|| format!("entry not found: {}", ctx.entry_key))?;
                let (item_url, created) = {
                    let (item, created) =
                        upsert_link(&mut entry, &parsed, kind, Some(&title), Some(&added_by));
                    (item.url.clone(), created)
                };
                if let Some(idx) = entry.links.iter().position(|l| l.url == item_url) {
                    record_pr_state(&mut entry, idx, &config);
                }
                let item = entry
                    .links
                    .iter()
                    .find(|l| l.url == item_url)
                    .cloned()
                    .ok_or_else(|| "link missing after upsert".to_string())?;
                save_entry(&mut entry)?;
                (entry, item, created)
            };
            push_metadata(&entry, ctx.workspace_id.as_deref());
            if as_json {
                println!(
                    "{}",
                    serde_json::to_string(&json!({
                        "created": created,
                        "link": item,
                        "entry_key": ctx.entry_key,
                    }))
                    .map_err(|e| e.to_string())?
                );
            } else {
                let verb = if created { "added" } else { "updated" };
                let label = item
                    .link_ref
                    .as_deref()
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| item.kind.as_str());
                println!("{}: {verb} [{label}] {}", ctx.entry_key, item.url);
            }
        }
        Commands::Remove {
            target,
            url,
            json: as_json,
        } => {
            let ctx = resolve_target(target.workspace.as_deref(), target.cwd.as_deref())?;
            let (entry, removed) = {
                let _guard = lock_entry(&ctx.entry_key)?;
                let mut entry = load_entry_strict(&ctx.entry_key, Some(&ctx))?
                    .ok_or_else(|| format!("entry not found: {}", ctx.entry_key))?;
                let removed = remove_link_from_entry(&mut entry, &url, ctx.checkout_path.as_deref());
                if removed > 0 {
                    save_entry(&mut entry)?;
                }
                (entry, removed)
            };
            push_metadata(&entry, ctx.workspace_id.as_deref());
            if as_json {
                println!(
                    "{}",
                    serde_json::to_string(&json!({
                        "removed": removed,
                        "entry_key": ctx.entry_key,
                    }))
                    .map_err(|e| e.to_string())?
                );
            } else {
                println!("{}: removed {removed} link(s)", ctx.entry_key);
            }
        }
        Commands::Edit {
            target,
            old_url,
            url,
            title,
            kind,
            json: as_json,
        } => {
            let ctx = resolve_target(target.workspace.as_deref(), target.cwd.as_deref())?;
            let base_dir = ctx.checkout_path.as_deref();
            let parsed = match url.as_deref() {
                Some(u) => Some(normalize_url(u, base_dir)?),
                None => None,
            };
            let (entry, item) = {
                let _guard = lock_entry(&ctx.entry_key)?;
                let mut entry = load_entry_strict(&ctx.entry_key, Some(&ctx))?
                    .ok_or_else(|| format!("entry not found: {}", ctx.entry_key))?;
                let idx = edit_link(
                    &mut entry,
                    &old_url,
                    parsed.as_ref(),
                    kind,
                    title.as_deref(),
                    base_dir,
                )?;
                if entry.links[idx].kind == LinkKind::Pr && entry.links[idx].pr_state.is_none() {
                    record_pr_state(&mut entry, idx, &config);
                }
                let item = entry.links[idx].clone();
                save_entry(&mut entry)?;
                (entry, item)
            };
            push_metadata(&entry, ctx.workspace_id.as_deref());
            if as_json {
                println!(
                    "{}",
                    serde_json::to_string(&json!({
                        "link": item,
                        "entry_key": ctx.entry_key,
                    }))
                    .map_err(|e| e.to_string())?
                );
            } else {
                let label = item
                    .link_ref
                    .as_deref()
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| item.kind.as_str());
                println!("{}: edited [{label}] {}", ctx.entry_key, item.url);
            }
        }
        Commands::Note {
            target,
            append,
            edit,
            template,
            text,
        } => {
            if template {
                println!("{}", note_format::template_help());
                return Ok(());
            }
            let body = text.join(" ").trim().to_string();
            if !edit && !append {
                note_format::validate(&body)?;
            }
            let ctx = resolve_target(target.workspace.as_deref(), target.cwd.as_deref())?;
            let np = note_path(&ctx.entry_key);
            fs::create_dir_all(notes_dir())
                .map_err(|e| format!("failed to create notes dir: {e}"))?;
            if edit {
                if !np.exists() {
                    let heading = ctx
                        .workspace_label
                        .as_deref()
                        .filter(|s| !s.is_empty())
                        .unwrap_or(&ctx.entry_key);
                    fs::write(&np, format!("# {heading}\n\n"))
                        .map_err(|e| format!("failed to write note file: {e}"))?;
                }
                let editor = env::var("EDITOR")
                    .ok()
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| "vi".to_string());
                let _ = Command::new(editor).arg(&np).status();
            } else {
                if body.is_empty() {
                    return Err("note text required unless --edit is set".to_string());
                }
                if append && np.exists() {
                    let existing = fs::read_to_string(&np).unwrap_or_default();
                    let trimmed = existing.trim_end();
                    let next = if trimmed.is_empty() {
                        format!("{body}\n")
                    } else {
                        format!("{trimmed}\n\n{body}\n")
                    };
                    fs::write(&np, next).map_err(|e| format!("failed to write note file: {e}"))?;
                } else {
                    fs::write(&np, format!("{body}\n"))
                        .map_err(|e| format!("failed to write note file: {e}"))?;
                }
            }
            let entry = {
                let _guard = lock_entry(&ctx.entry_key)?;
                let mut entry = load_entry_strict(&ctx.entry_key, Some(&ctx))?
                    .ok_or_else(|| format!("entry not found: {}", ctx.entry_key))?;
                entry.note_file = Some(np.to_string_lossy().into_owned());
                save_entry(&mut entry)?;
                entry
            };
            push_metadata(&entry, ctx.workspace_id.as_deref());
            println!("{}", np.display());
        }
        Commands::Sync {
            target,
            all,
            force,
            notify,
            json: as_json,
            state_file,
        } => {
            let mut sync_all = all;
            let mut state: Option<PickerState> = None;
            if !sync_all
                && let Some(ref sf) = state_file
            {
                let text = fs::read_to_string(sf)
                    .map_err(|e| format!("failed to read state file: {e}"))?;
                let parsed: PickerState =
                    serde_json::from_str(&text).map_err(|e| format!("invalid state file: {e}"))?;
                sync_all = parsed.mode == PickerMode::All;
                state = Some(parsed);
            }
            if sync_all {
                let (checked, updated) = sync_all_workspaces(force, &config)?;
                let message = format!("synced {checked} workspace(s), updated {updated}");
                if notify {
                    notify_sync(&message);
                }
                if as_json {
                    println!(
                        "{}",
                        serde_json::to_string(&json!({
                            "checked": checked,
                            "updated": updated,
                        }))
                        .map_err(|e| e.to_string())?
                    );
                } else {
                    println!("{message}");
                }
                return Ok(());
            }
            let ctx = if let Some(st) = state {
                match st.current_ws.as_deref().filter(|s| !s.is_empty()) {
                    Some(ws_id) => resolve_target(Some(ws_id), None)?,
                    None => resolve_target(None, None)?,
                }
            } else {
                resolve_target(target.workspace.as_deref(), target.cwd.as_deref())?
            };
            let (entry, changed) = sync_entry(&ctx, force, &config)?;
            let verb = if changed { "updated" } else { "unchanged" };
            let message = format!("{}: sync {verb}", ctx.entry_key);
            if notify {
                notify_sync(&message);
            }
            if as_json {
                println!(
                    "{}",
                    serde_json::to_string(&json!({
                        "changed": changed,
                        "entry": entry,
                    }))
                    .map_err(|e| e.to_string())?
                );
            } else {
                println!("{message}");
            }
        }
        Commands::Show {
            target,
            json: as_json,
        } => {
            let workspaces = list_live_workspaces();
            let ctx = resolve_target_with_workspaces(
                target.workspace.as_deref(),
                target.cwd.as_deref(),
                &workspaces,
            )?;
            let entry = load_entry_strict(&ctx.entry_key, Some(&ctx))?
                .ok_or_else(|| format!("entry not found: {}", ctx.entry_key))?;
            let enriched = enrich_entry(entry, &index_workspaces(&workspaces));
            if as_json {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&enriched).map_err(|e| e.to_string())?
                );
            } else {
                println!("{}", format_entry_human(&enriched));
            }
        }
        Commands::Find {
            query,
            archived,
            json: as_json,
        } => {
            let q = query.join(" ").trim().to_string();
            let entries = load_all_entries(archived, None);
            let matches: Vec<EnrichedEntry> = entries
                .into_iter()
                .filter(|e| entry_matches_query(e, &q))
                .collect();
            if as_json {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&matches).map_err(|e| e.to_string())?
                );
            } else if matches.is_empty() {
                println!("No matching workspaces found.");
            } else {
                for (idx, entry) in matches.iter().enumerate() {
                    if idx > 0 {
                        println!();
                    }
                    println!("{}", format_entry_human(entry));
                }
            }
        }
        Commands::Reply { url, wait } => reply::cmd_reply(&url, wait)?,
        Commands::Picker { target, mode } => {
            let resolved_mode = mode.unwrap_or(config.picker.default_mode);
            cmd_picker(
                target.workspace.as_deref(),
                target.cwd.as_deref(),
                resolved_mode,
                &config,
            )?;
        }
        Commands::PluginEvent { event } => {
            cmd_plugin_event(event, &config)?;
        }
        Commands::PluginOpenPicker { mode } => {
            cmd_plugin_open_picker(mode)?;
        }
        Commands::PluginOpenLink => {}
        Commands::PickerLines { state_file } => {
            cmd_picker_lines(&state_file)?;
        }
        Commands::PickerHeader { state_file } => {
            cmd_picker_header(&state_file)?;
        }
        Commands::PickerToggle {
            state_file,
            field,
            lines_file,
            header_file,
        } => {
            cmd_picker_toggle(
                &state_file,
                field,
                lines_file.as_deref(),
                header_file.as_deref(),
            )?;
        }
        Commands::Preview {
            entry_key,
            selected_url,
        } => {
            cmd_preview(&entry_key, &selected_url);
        }
        Commands::PickerAction {
            action,
            entry_key,
            action_type,
            url,
            ws_id,
            checkout,
            live_status,
            state_file,
            query,
            selected_file,
        } => {
            perform_picker_action(
                &action,
                &[
                    &entry_key,
                    &action_type,
                    &url,
                    &ws_id,
                    &checkout,
                    &live_status,
                ],
                state_file.as_deref(),
                &query,
                selected_file.as_deref(),
                &config,
            );
        }
    }
    Ok(())
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    if matches!(cli.command, Commands::PluginOpenLink) {
        return match cmd_plugin_open_link() {
            Ok(()) => ExitCode::SUCCESS,
            Err((code, err)) => {
                eprintln!("herdr-attachments: {err}");
                ExitCode::from(code)
            }
        };
    }
    match run(cli) {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("herdr-attachments: {err}");
            ExitCode::from(2)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::CommandFactory;

    #[test]
    fn visible_subcommands_and_args_are_described() {
        for sub in Cli::command().get_subcommands().filter(|c| !c.is_hide_set()) {
            let name = sub.get_name();
            assert!(sub.get_about().is_some(), "{name}: add #[command(about = ...)]");
            for arg in sub.get_arguments().filter(|a| !a.is_hide_set()) {
                let id = arg.get_id();
                assert!(arg.get_help().is_some(), "{name} {id}: add #[arg(help = ...)]");
            }
        }
    }
}
