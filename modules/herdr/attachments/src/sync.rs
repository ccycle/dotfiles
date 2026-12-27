use std::collections::BTreeMap;
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;
use std::time::{SystemTime, UNIX_EPOCH};

pub use herdr_pr_state::lookup_pr_state;

use crate::config::AppConfig;
use crate::git_ws::{
    context_from_workspace, index_workspaces, list_live_workspaces, match_workspace_for_entry,
};
use crate::model::{BADGE_TOKENS, Entry, Link, LinkKind, PrState, TargetContext, badge_tokens};
use crate::proc_util::{herdr_bin, run_cmd};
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

pub fn record_pr_state(entry: &mut Entry, link_idx: usize, config: &AppConfig) {
    let (kind, url) = match entry.links.get(link_idx) {
        Some(item) => (item.kind, item.url.clone()),
        None => return,
    };
    if kind != LinkKind::Pr {
        return;
    }
    let dir = entry.checkout_path.as_deref().map(Path::new);
    if let Some((state, status)) = lookup_pr_state(&url, dir, &config.forges)
        && let Some(item) = entry.links.get_mut(link_idx)
    {
        item.pr_state = Some(state);
        item.pr_status = status;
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
        if let Some((state, status)) = lookup_pr_state(&url, dir, &config.forges)
            && (entry.links[idx].pr_state, entry.links[idx].pr_status) != (Some(state), status)
        {
            entry.links[idx].pr_state = Some(state);
            entry.links[idx].pr_status = status;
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
    use crate::model::{Ci, Mergeability, PrState, PrStatus, Review};
    use herdr_pr_state::{
        pr_state_from_forgejo, pr_state_from_gh, pr_status_from_forgejo, pr_status_from_gh,
    };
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

    #[test]
    fn pr_status_from_gh_fields() {
        let st = pr_status_from_gh(&json!({
            "reviewDecision": "CHANGES_REQUESTED",
            "mergeable": "CONFLICTING",
            "author": {"login": "me"},
            "statusCheckRollup": [
                {"__typename": "CheckRun", "status": "COMPLETED", "conclusion": "SUCCESS"},
                {"__typename": "CheckRun", "status": "IN_PROGRESS", "conclusion": ""},
            ],
            "comments": [
                {"author": {"login": "bob"}, "createdAt": "2026-01-01T00:00:00Z"},
                {"author": {"login": "me"}, "createdAt": "2026-01-02T00:00:00Z"},
            ],
            "latestReviews": [
                {"author": {"login": "bob"}, "state": "COMMENTED", "submittedAt": "2026-01-03T00:00:00Z"},
            ],
        }));
        assert_eq!(
            st,
            PrStatus {
                review: Review::ChangesRequested,
                mergeability: Mergeability::Conflicts,
                ci: Ci::Running,
                awaiting_reply: true,
            }
        );
        let st = pr_status_from_gh(&json!({
            "reviewDecision": "",
            "mergeable": "MERGEABLE",
            "author": {"login": "me"},
            "statusCheckRollup": [
                {"__typename": "StatusContext", "state": "ERROR"},
                {"__typename": "CheckRun", "status": "QUEUED", "conclusion": ""},
            ],
            "comments": [{"author": {"login": "me"}, "createdAt": "2026-01-02T00:00:00Z"}],
            "latestReviews": [],
        }));
        assert_eq!(
            (st.review, st.mergeability, st.ci, st.awaiting_reply),
            (
                Review::NotRequired,
                Mergeability::Mergeable,
                Ci::Failing,
                false
            )
        );
        assert_eq!(
            pr_status_from_gh(&json!({"statusCheckRollup": []})).ci,
            Ci::NoChecks
        );
    }

    #[test]
    fn pr_status_from_forgejo_fields() {
        let pr = json!({"user": {"login": "me"}, "draft": false, "mergeable": true, "requested_reviewers": [{"login": "bob"}]});
        let ok = json!({"state": "success", "total_count": 6});
        let reviews = [
            json!({"user": {"login": "bob"}, "state": "REQUEST_CHANGES", "dismissed": false, "submitted_at": "2026-12-26T10:00:00+09:00"}),
            json!({"user": {"login": "bob"}, "state": "APPROVED", "dismissed": false, "submitted_at": "2026-12-26T11:00:00+09:00"}),
            json!({"user": {"login": "eve"}, "state": "REQUEST_CHANGES", "dismissed": true, "submitted_at": "2026-12-26T11:00:00+09:00"}),
        ];
        let st = pr_status_from_forgejo(&pr, &reviews, &[], &ok);
        assert_eq!(
            st,
            PrStatus {
                review: Review::Approved,
                mergeability: Mergeability::Mergeable,
                ci: Ci::Passing,
                awaiting_reply: false,
            }
        );
        assert_eq!(
            pr_status_from_forgejo(&pr, &[], &[], &ok).review,
            Review::Pending
        );

        let draft = json!({"user": {"login": "me"}, "draft": true, "mergeable": false, "requested_reviewers": []});
        let comments = [
            json!({"user": {"login": "me"}, "created_at": "2026-12-26T14:00:00+09:00"}),
            json!({"user": {"login": "bob"}, "created_at": "2026-12-26T06:00:00Z"}),
        ];
        let pending = json!({"state": "pending", "total_count": 2});
        let st = pr_status_from_forgejo(&draft, &[], &comments, &pending);
        assert_eq!(
            st,
            PrStatus {
                review: Review::NotRequired,
                mergeability: Mergeability::Unknown,
                ci: Ci::Running,
                awaiting_reply: true,
            }
        );
        let open_conflict = json!({"user": {"login": "me"}, "draft": false, "mergeable": false});
        let none = json!({"state": "", "total_count": 0});
        let st = pr_status_from_forgejo(&open_conflict, &[], &[], &none);
        assert_eq!(
            (st.mergeability, st.ci),
            (Mergeability::Conflicts, Ci::NoChecks)
        );
    }
}
