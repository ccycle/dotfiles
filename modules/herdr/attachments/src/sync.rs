use std::collections::BTreeMap;
use std::path::Path;
use std::str::FromStr;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;
use std::time::{SystemTime, UNIX_EPOCH};

use regex::Regex;
use serde_json::Value;

use crate::config::{AppConfig, ForgeCli, ForgeConfig};
use crate::git_ws::{
    context_from_workspace, index_workspaces, list_live_workspaces, match_workspace_for_entry,
};
use crate::model::{
    BADGE_TOKENS, Entry, Link, LinkKind, PrState, TargetContext, badge_tokens,
};
use crate::proc_util::{curl_bin, direnv_env, herdr_bin, run_cmd, run_cmd_with_env, which};
use crate::store::{entry_path, load_entry_strict, lock_entry, save_entry};

const MAX_SYNC_WORKERS: usize = 8;
const SYNC_PROGRESS_SOURCE: &str = "herdr-attachments-sync";
const SYNC_PROGRESS_TOKEN: &str = "attachments_sync";
const SYNC_PROGRESS_GLYPH: &str = "↻";
const SYNC_PROGRESS_TTL_MS: &str = "30000";

fn now_epoch_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

struct SyncProgressGuard {
    workspace_id: Option<String>,
    active: bool,
}

impl SyncProgressGuard {
    fn start(workspace_id: Option<&str>, show_progress: bool) -> Self {
        if !show_progress {
            return Self {
                workspace_id: None,
                active: false,
            };
        }
        let Some(ws_id) = workspace_id.filter(|s| !s.is_empty()) else {
            return Self {
                workspace_id: None,
                active: false,
            };
        };
        let hb = herdr_bin();
        let token_arg = format!("{SYNC_PROGRESS_TOKEN}={SYNC_PROGRESS_GLYPH}");
        let _ = run_cmd(
            &hb,
            &[
                "workspace",
                "report-metadata",
                ws_id,
                "--source",
                SYNC_PROGRESS_SOURCE,
                "--token",
                &token_arg,
                "--ttl-ms",
                SYNC_PROGRESS_TTL_MS,
            ],
            None,
            2,
        );
        Self {
            workspace_id: Some(ws_id.to_string()),
            active: true,
        }
    }
}

impl Drop for SyncProgressGuard {
    fn drop(&mut self) {
        if self.active
            && let Some(ref ws_id) = self.workspace_id
        {
            let hb = herdr_bin();
            let _ = run_cmd(
                &hb,
                &[
                    "workspace",
                    "report-metadata",
                    ws_id,
                    "--source",
                    SYNC_PROGRESS_SOURCE,
                    "--clear-token",
                    SYNC_PROGRESS_TOKEN,
                ],
                None,
                2,
            );
        }
    }
}

pub fn pr_state_from_gh(item: &Value) -> Option<PrState> {
    let state = item
        .get("state")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_lowercase();
    if state == "open" && item.get("isDraft").and_then(Value::as_bool).unwrap_or(false) {
        return Some(PrState::Draft);
    }
    PrState::from_str(&state).ok()
}

pub fn pr_state_from_forgejo(item: &Value) -> Option<PrState> {
    if item.get("merged").and_then(Value::as_bool).unwrap_or(false) {
        return Some(PrState::Merged);
    }
    let state_raw = item.get("state").and_then(Value::as_str).unwrap_or("");
    if state_raw == "open" && item.get("draft").and_then(Value::as_bool).unwrap_or(false) {
        return Some(PrState::Draft);
    }
    PrState::from_str(&state_raw.to_lowercase()).ok()
}

pub fn lookup_pr_state(
    url: &str,
    workspace_dir: Option<&Path>,
    forges: &BTreeMap<String, ForgeConfig>,
) -> Option<PrState> {
    static HOST_PATH_RE: OnceLock<Regex> = OnceLock::new();
    let host_path_re = HOST_PATH_RE.get_or_init(|| {
        Regex::new(r"^https://([^/]+)(/[^?#]*)").expect("valid host path regex")
    });
    let caps = host_path_re.captures(url)?;
    let host = caps[1].to_lowercase();
    let path = &caps[2];
    let forge = forges.get(&host)?;

    match forge.cli {
        ForgeCli::Gh => {
            static GH_PATH_RE: OnceLock<Regex> = OnceLock::new();
            let gh_re = GH_PATH_RE.get_or_init(|| {
                Regex::new(r"^/([^/]+/[^/]+)/pull/(\d+)").expect("valid gh path regex")
            });
            let path_caps = gh_re.captures(path)?;
            if which("gh").is_none() {
                return None;
            }
            let pr_url = format!("https://{}/{}/pull/{}", &caps[1], &path_caps[1], &path_caps[2]);
            let workspace_dir = workspace_dir.filter(|d| d.is_dir());
            let env_diff = workspace_dir.map(direnv_env).unwrap_or_default();
            let res = run_cmd_with_env(
                "gh",
                &["pr", "view", &pr_url, "--json", "state,isDraft"],
                workspace_dir,
                &env_diff,
                4,
            )?;
            if res.success() {
                let val: Value = serde_json::from_str(&res.stdout).ok()?;
                return pr_state_from_gh(&val);
            }
            None
        }
        ForgeCli::Fj => {
            static FJ_PATH_RE: OnceLock<Regex> = OnceLock::new();
            let fj_re = FJ_PATH_RE.get_or_init(|| {
                Regex::new(r"^/([^/]+)/([^/]+)/pulls/(\d+)").expect("valid fj path regex")
            });
            let path_caps = fj_re.captures(path)?;
            let api_url = format!(
                "https://{}/api/v1/repos/{}/{}/pulls/{}",
                &caps[1], &path_caps[1], &path_caps[2], &path_caps[3]
            );
            let curl = curl_bin();
            let res = run_cmd(&curl, &["-fsS", "--max-time", "3", &api_url], None, 4)?;
            if res.success() {
                let val: Value = serde_json::from_str(&res.stdout).ok()?;
                return pr_state_from_forgejo(&val);
            }
            None
        }
    }
}

pub fn record_pr_state(entry: &mut Entry, link_idx: usize, config: &AppConfig) {
    let (kind, url) = match entry.links.get(link_idx) {
        Some(item) => (item.kind, item.url.clone()),
        None => return,
    };
    if kind != LinkKind::Pr {
        return;
    }
    let dir = entry.checkout_path.as_deref().map(Path::new);
    if let Some(state) = lookup_pr_state(&url, dir, &config.forges)
        && let Some(item) = entry.links.get_mut(link_idx)
    {
        item.pr_state = Some(state);
        entry.last_pr_sync_at = Some(now_epoch_secs());
    }
}

pub fn push_metadata(entry: &Entry, workspace_id: Option<&str>) {
    let resolved_id: Option<String> = match workspace_id.filter(|s| !s.is_empty()) {
        Some(id) => Some(id.to_string()),
        None => {
            let workspaces = list_live_workspaces();
            let index = index_workspaces(&workspaces);
            match_workspace_for_entry(entry, &index).and_then(|w| w.workspace_id.clone())
        }
    };
    let Some(ws_id) = resolved_id else {
        return;
    };
    let expected = badge_tokens(entry);
    let mut owned_args: Vec<String> = vec![
        "workspace".to_string(),
        "report-metadata".to_string(),
        ws_id,
        "--source".to_string(),
        "herdr-attachments".to_string(),
    ];
    for &token in BADGE_TOKENS {
        if let Some(val) = expected.get(token) {
            owned_args.push("--token".to_string());
            owned_args.push(format!("{token}={val}"));
        } else {
            owned_args.push("--clear-token".to_string());
            owned_args.push(token.to_string());
        }
    }
    let arg_refs: Vec<&str> = owned_args.iter().map(String::as_str).collect();
    let hb = herdr_bin();
    let _ = run_cmd(&hb, &arg_refs, None, 2);
}

fn is_refreshable_pr(item: &Link) -> bool {
    item.kind == LinkKind::Pr && !item.pr_state.is_some_and(PrState::is_terminal)
}

fn refresh_pr_states(
    ctx: &TargetContext,
    force: bool,
    config: &AppConfig,
) -> Result<(Entry, bool, Option<SyncProgressGuard>), String> {
    let now_ts = now_epoch_secs();
    let _guard = lock_entry(&ctx.entry_key)?;
    let mut entry = load_entry_strict(&ctx.entry_key, Some(ctx))?
        .ok_or_else(|| format!("entry not found: {}", ctx.entry_key))?;
    let refreshable_indices: Vec<usize> = entry
        .links
        .iter()
        .enumerate()
        .filter(|(_, item)| is_refreshable_pr(item))
        .map(|(i, _)| i)
        .collect();
    if refreshable_indices.is_empty() {
        return Ok((entry, false, None));
    }
    let last_sync = entry.last_pr_sync_at.unwrap_or(0);
    if !force && (now_ts - last_sync) < config.sync.ttl_seconds {
        return Ok((entry, false, None));
    }
    let progress = SyncProgressGuard::start(ctx.workspace_id.as_deref(), config.sync.show_progress);
    entry.last_pr_sync_at = Some(now_ts);
    let mut changed = false;
    for idx in refreshable_indices {
        let url = entry.links[idx].url.clone();
        let dir = entry.checkout_path.as_deref().map(Path::new);
        if let Some(state) = lookup_pr_state(&url, dir, &config.forges)
            && entry.links[idx].pr_state != Some(state)
        {
            entry.links[idx].pr_state = Some(state);
            changed = true;
        }
    }
    save_entry(&mut entry)?;
    Ok((entry, changed, Some(progress)))
}

pub fn sync_entry(
    ctx: &TargetContext,
    force: bool,
    config: &AppConfig,
) -> Result<(Entry, bool), String> {
    let (entry, changed, _progress) = refresh_pr_states(ctx, force, config)?;
    let stale = ctx.tokens.as_ref().is_some_and(|shown| {
        let filtered: BTreeMap<String, String> = shown
            .iter()
            .filter(|(k, _)| BADGE_TOKENS.contains(&k.as_str()))
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        filtered != badge_tokens(&entry)
    });
    if changed || stale {
        push_metadata(&entry, ctx.workspace_id.as_deref());
    }
    Ok((entry, changed))
}

pub fn sync_all_workspaces(force: bool, config: &AppConfig) -> Result<(usize, usize), String> {
    let workspaces = list_live_workspaces();
    let mut targets = Vec::new();
    for ws in &workspaces {
        let has_wt = ws
            .worktree
            .as_ref()
            .and_then(|w| w.checkout_path.as_deref())
            .is_some_and(|s| !s.is_empty());
        let ctx = context_from_workspace(ws);
        if !has_wt && !entry_path(&ctx.entry_key).exists() {
            continue;
        }
        targets.push(ctx);
    }
    let checked = targets.len();
    if checked <= 1 {
        let mut updated = 0;
        for ctx in &targets {
            if sync_entry(ctx, force, config)?.1 {
                updated += 1;
            }
        }
        return Ok((checked, updated));
    }

    let worker_count = checked.min(MAX_SYNC_WORKERS);
    let next_idx = AtomicUsize::new(0);
    let updated = AtomicUsize::new(0);
    let results: Vec<Result<(), String>> = thread::scope(|scope| {
        let handles: Vec<_> = (0..worker_count)
            .map(|_| {
                scope.spawn(|| {
                    while let idx = next_idx.fetch_add(1, Ordering::Relaxed)
                        && idx < targets.len()
                    {
                        if sync_entry(&targets[idx], force, config)?.1 {
                            updated.fetch_add(1, Ordering::Relaxed);
                        }
                    }
                    Ok(())
                })
            })
            .collect();
        handles
            .into_iter()
            .map(|h| {
                h.join()
                    .unwrap_or_else(|_| Err("sync worker panicked".to_string()))
            })
            .collect()
    });
    for res in results {
        res?;
    }
    Ok((checked, updated.load(Ordering::Relaxed)))
}

pub fn notify_sync(message: &str) {
    let hb = herdr_bin();
    let _ = run_cmd(
        &hb,
        &[
            "notification",
            "show",
            "Synced workspace contents",
            "--body",
            message,
        ],
        None,
        2,
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn pr_state_normalization() {
        assert_eq!(
            pr_state_from_gh(&json!({"state": "OPEN", "isDraft": true})),
            Some(PrState::Draft)
        );
        assert_eq!(
            pr_state_from_gh(&json!({"state": "OPEN", "isDraft": false})),
            Some(PrState::Open)
        );
        assert_eq!(
            pr_state_from_gh(&json!({"state": "MERGED", "isDraft": false})),
            Some(PrState::Merged)
        );
        assert_eq!(
            pr_state_from_gh(&json!({"state": "CLOSED", "isDraft": false})),
            Some(PrState::Closed)
        );

        assert_eq!(
            pr_state_from_forgejo(&json!({"state": "open", "draft": true, "merged": false})),
            Some(PrState::Draft)
        );
        assert_eq!(
            pr_state_from_forgejo(&json!({"state": "open", "draft": false, "merged": false})),
            Some(PrState::Open)
        );
        assert_eq!(
            pr_state_from_forgejo(&json!({"state": "closed", "draft": false, "merged": true})),
            Some(PrState::Merged)
        );
        assert_eq!(
            pr_state_from_forgejo(&json!({"state": "closed", "draft": false, "merged": false})),
            Some(PrState::Closed)
        );
    }
}
