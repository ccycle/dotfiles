use std::collections::HashMap;
use std::env;
use std::fs;
use std::path::Path;
use std::sync::OnceLock;

use regex::Regex;
use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::model::{EnrichedEntry, Entry, LiveAgent, LiveStatus, LiveWorkspace, TargetContext};
use crate::proc_util::{herdr_bin, run_cmd};
use crate::store::{entries_dir, note_text_for, realpath, realpath_str};

const GIT_HEAD_BRANCH_PREFIX: &str = "ref: refs/heads/";
const GIT_REFTABLE_HEAD_PLACEHOLDER: &str = ".invalid";

pub struct GitInfo {
    pub repo_key: String,
    pub repo_name: String,
    pub branch: String,
    pub checkout_path: String,
}

pub struct WorkspaceIndex<'a> {
    pub checkout: HashMap<String, &'a LiveWorkspace>,
    pub repo_branch: HashMap<(String, String), &'a LiveWorkspace>,
    pub label: HashMap<String, &'a LiveWorkspace>,
}

pub fn sanitize_slug(value: &str, max_len: usize) -> String {
    static RE: OnceLock<Regex> = OnceLock::new();
    let re = RE.get_or_init(|| Regex::new(r"[^A-Za-z0-9._-]+").expect("valid slug regex"));
    let replaced = re.replace_all(value.trim(), "-");
    let cleaned = replaced.trim_matches(|c| c == '-' || c == '.');
    let base = if cleaned.is_empty() {
        "unnamed"
    } else {
        cleaned
    };
    base.chars().take(max_len).collect()
}

fn sha256_hex(input: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(input.as_bytes());
    let digest = hasher.finalize();
    let mut hex = String::with_capacity(digest.len() * 2);
    for byte in digest {
        hex.push_str(&format!("{byte:02x}"));
    }
    hex
}

pub fn make_git_entry_key(repo_key: &str, branch: &str, checkout_path: &str) -> String {
    let repo_hash = &sha256_hex(&realpath_str(repo_key))[..12];
    if !branch.is_empty() {
        format!("{repo_hash}__{}", sanitize_slug(branch, 80))
    } else {
        let path_hash = &sha256_hex(&realpath_str(checkout_path))[..8];
        format!("{repo_hash}__detached-{path_hash}")
    }
}

pub fn make_ws_entry_key(label: &str) -> String {
    format!("ws__{}", sanitize_slug(label, 80))
}

pub fn herdr_json(args: &[&str], timeout_secs: u64) -> Option<Value> {
    let hb = herdr_bin();
    let proc = run_cmd(&hb, args, None, timeout_secs)?;
    if !proc.success() || proc.stdout.trim().is_empty() {
        return None;
    }
    serde_json::from_str(&proc.stdout).ok()
}

pub fn list_live_workspaces() -> Vec<LiveWorkspace> {
    let Some(data) = herdr_json(&["workspace", "list"], 4) else {
        return Vec::new();
    };
    data.get("result")
        .and_then(|r| r.get("workspaces"))
        .and_then(|v| serde_json::from_value(v.clone()).ok())
        .unwrap_or_default()
}

pub fn get_workspace(workspace_id: &str) -> Option<LiveWorkspace> {
    let data = herdr_json(&["workspace", "get", workspace_id], 4)?;
    let result = data.get("result")?;
    let ws_val = result.get("workspace").unwrap_or(result);
    if ws_val.is_null() {
        return None;
    }
    let ws: LiveWorkspace = serde_json::from_value(ws_val.clone()).ok()?;
    if ws.workspace_id.is_none() && ws.label.is_none() && ws.worktree.is_none() {
        return None;
    }
    Some(ws)
}

pub fn list_live_agents() -> Vec<LiveAgent> {
    let Some(data) = herdr_json(&["agent", "list"], 4) else {
        return Vec::new();
    };
    data.get("result")
        .and_then(|r| r.get("agents"))
        .and_then(|v| serde_json::from_value(v.clone()).ok())
        .unwrap_or_default()
}

pub fn git_info(cwd: &str) -> Option<GitInfo> {
    let proc_common = run_cmd(
        "git",
        &[
            "-C",
            cwd,
            "rev-parse",
            "--path-format=absolute",
            "--git-common-dir",
        ],
        None,
        5,
    )?;
    if !proc_common.success() {
        return None;
    }
    let common_dir = realpath_str(proc_common.stdout.trim());
    let proc_top = run_cmd("git", &["-C", cwd, "rev-parse", "--show-toplevel"], None, 5);
    let checkout_path = match proc_top {
        Some(ref p) if p.success() => realpath_str(p.stdout.trim()),
        _ => realpath_str(cwd),
    };
    let proc_branch = run_cmd("git", &["-C", cwd, "branch", "--show-current"], None, 5);
    let branch = match proc_branch {
        Some(ref p) if p.success() => p.stdout.trim().to_string(),
        _ => String::new(),
    };
    let repo_name = Path::new(&common_dir)
        .parent()
        .and_then(|p| p.file_name())
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    Some(GitInfo {
        repo_key: common_dir,
        repo_name,
        branch,
        checkout_path,
    })
}

pub fn fast_git_branch(checkout_path: &str) -> String {
    let dot_git = Path::new(checkout_path).join(".git");
    let head_result = if dot_git.is_file() {
        fs::read_to_string(&dot_git).ok().and_then(|raw| {
            let trimmed = raw.trim();
            let gitdir = trimmed.strip_prefix("gitdir:").unwrap_or(trimmed).trim();
            let head_file = Path::new(checkout_path).join(gitdir).join("HEAD");
            fs::read_to_string(head_file).ok()
        })
    } else {
        fs::read_to_string(dot_git.join("HEAD")).ok()
    };
    let head = head_result.unwrap_or_default();
    let head = head.trim();

    if let Some(branch) = head.strip_prefix(GIT_HEAD_BRANCH_PREFIX)
        && branch != GIT_REFTABLE_HEAD_PLACEHOLDER
    {
        return branch.to_string();
    }
    if (head.len() == 40 || head.len() == 64)
        && head
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    {
        return String::new();
    }
    let proc = run_cmd(
        "git",
        &["-C", checkout_path, "branch", "--show-current"],
        None,
        5,
    );
    match proc {
        Some(p) if p.success() => p.stdout.trim().to_string(),
        _ => String::new(),
    }
}

pub fn index_workspaces(workspaces: &[LiveWorkspace]) -> WorkspaceIndex<'_> {
    let mut by_checkout = HashMap::new();
    let mut by_repo_branch = HashMap::new();
    let mut by_label = HashMap::new();
    for ws in workspaces {
        let wt = ws.worktree.as_ref();
        let cp = wt
            .and_then(|w| w.checkout_path.as_deref())
            .filter(|s| !s.is_empty());
        let rk = wt
            .and_then(|w| w.repo_key.as_deref())
            .filter(|s| !s.is_empty());
        if let Some(cp) = cp {
            by_checkout.entry(realpath_str(cp)).or_insert(ws);
            if let Some(rk) = rk {
                let branch = fast_git_branch(cp);
                if !branch.is_empty() {
                    by_repo_branch
                        .entry((realpath_str(rk), branch))
                        .or_insert(ws);
                }
            }
        } else if let Some(label) = ws.label.as_deref().filter(|s| !s.is_empty()) {
            by_label.entry(label.to_string()).or_insert(ws);
        }
    }
    WorkspaceIndex {
        checkout: by_checkout,
        repo_branch: by_repo_branch,
        label: by_label,
    }
}

pub fn match_workspace_for_entry<'a>(
    entry: &Entry,
    index: &WorkspaceIndex<'a>,
) -> Option<&'a LiveWorkspace> {
    if let Some(checkout) = entry.checkout_path.as_deref().filter(|s| !s.is_empty())
        && let Some(ws) = index.checkout.get(&realpath_str(checkout))
    {
        return Some(*ws);
    }
    if let (Some(rk), Some(branch)) = (
        entry.repo_key.as_deref().filter(|s| !s.is_empty()),
        entry.branch.as_deref().filter(|s| !s.is_empty()),
    ) {
        return index
            .repo_branch
            .get(&(realpath_str(rk), branch.to_string()))
            .copied();
    }
    if entry.repo_key.as_deref().is_none_or(str::is_empty)
        && let Some(label) = entry.workspace_label.as_deref().filter(|s| !s.is_empty())
    {
        return index.label.get(label).copied();
    }
    None
}

pub fn context_from_workspace(ws: &LiveWorkspace) -> TargetContext {
    let wt = ws.worktree.as_ref();
    let checkout_path = wt
        .and_then(|w| w.checkout_path.as_deref())
        .filter(|s| !s.is_empty());
    if let Some(cp) = checkout_path {
        let rk = wt
            .and_then(|w| w.repo_key.as_deref())
            .filter(|s| !s.is_empty());
        if let Some(rk) = rk
            && Path::new(cp).is_dir()
        {
            let real_repo_key = realpath_str(rk);
            let real_checkout = realpath_str(cp);
            let branch = fast_git_branch(&real_checkout);
            let repo_name = wt
                .and_then(|w| w.repo_name.clone())
                .filter(|s| !s.is_empty())
                .or_else(|| {
                    Path::new(&real_repo_key)
                        .parent()
                        .and_then(|p| p.file_name())
                        .map(|s| s.to_string_lossy().into_owned())
                });
            return TargetContext {
                entry_key: make_git_entry_key(&real_repo_key, &branch, &real_checkout),
                is_git: true,
                repo_key: Some(real_repo_key),
                repo_name,
                branch: Some(branch),
                checkout_path: Some(real_checkout),
                workspace_id: ws.workspace_id.clone(),
                workspace_label: ws.label.clone(),
                tokens: Some(ws.tokens.clone().unwrap_or_default()),
            };
        }
        if let Some(info) = git_info(cp) {
            return TargetContext {
                entry_key: make_git_entry_key(&info.repo_key, &info.branch, &info.checkout_path),
                is_git: true,
                repo_key: Some(info.repo_key),
                repo_name: Some(info.repo_name),
                branch: Some(info.branch),
                checkout_path: Some(info.checkout_path),
                workspace_id: ws.workspace_id.clone(),
                workspace_label: ws.label.clone(),
                tokens: Some(ws.tokens.clone().unwrap_or_default()),
            };
        }
    }
    let label = ws
        .label
        .as_deref()
        .filter(|s| !s.is_empty())
        .or_else(|| ws.workspace_id.as_deref().filter(|s| !s.is_empty()))
        .unwrap_or("workspace")
        .to_string();
    TargetContext {
        entry_key: make_ws_entry_key(&label),
        is_git: false,
        repo_key: wt.and_then(|w| w.repo_key.clone()),
        repo_name: wt.and_then(|w| w.repo_name.clone()),
        branch: None,
        checkout_path: checkout_path.map(str::to_string),
        workspace_id: ws.workspace_id.clone(),
        workspace_label: Some(label),
        tokens: Some(ws.tokens.clone().unwrap_or_default()),
    }
}

pub fn resolve_target_with_workspaces(
    workspace_arg: Option<&str>,
    cwd_arg: Option<&str>,
    workspaces: &[LiveWorkspace],
) -> Result<TargetContext, String> {
    let match_ws_for_checkout = |checkout_path: &str| -> Option<&LiveWorkspace> {
        let real_target = realpath_str(checkout_path);
        workspaces.iter().find(|ws| {
            ws.worktree
                .as_ref()
                .and_then(|wt| wt.checkout_path.as_deref())
                .filter(|s| !s.is_empty())
                .is_some_and(|cp| realpath_str(cp) == real_target)
        })
    };

    if let Some(ws_arg) = workspace_arg
        && !ws_arg.is_empty()
    {
        let matched = workspaces
            .iter()
            .find(|ws| {
                ws.workspace_id.as_deref() == Some(ws_arg) || ws.label.as_deref() == Some(ws_arg)
            })
            .cloned()
            .or_else(|| get_workspace(ws_arg));
        let ws = matched.ok_or_else(|| format!("workspace not found: {ws_arg}"))?;
        return Ok(context_from_workspace(&ws));
    }

    let resolved_cwd: Option<String> = if let Some(cwd) = cwd_arg
        && !cwd.is_empty()
    {
        Some(cwd.to_string())
    } else if let Ok(env_ws_id) = env::var("HERDR_WORKSPACE_ID")
        && !env_ws_id.is_empty()
    {
        let ws = workspaces
            .iter()
            .find(|w| w.workspace_id.as_deref() == Some(env_ws_id.as_str()))
            .cloned()
            .or_else(|| get_workspace(&env_ws_id));
        if let Some(ws) = ws {
            return Ok(context_from_workspace(&ws));
        }
        Some(
            env::current_dir()
                .map_err(|e| format!("failed to read current directory: {e}"))?
                .to_string_lossy()
                .into_owned(),
        )
    } else {
        Some(
            env::current_dir()
                .map_err(|e| format!("failed to read current directory: {e}"))?
                .to_string_lossy()
                .into_owned(),
        )
    };

    let cwd = resolved_cwd.as_deref().unwrap_or(".");
    let info = git_info(cwd);
    let ws = match_ws_for_checkout(
        info.as_ref()
            .map(|i| i.checkout_path.as_str())
            .unwrap_or(cwd),
    );
    if let Some(info) = info {
        let label = ws.and_then(|w| w.label.clone()).or_else(|| {
            Path::new(&info.checkout_path)
                .file_name()
                .map(|s| s.to_string_lossy().into_owned())
        });
        return Ok(TargetContext {
            entry_key: make_git_entry_key(&info.repo_key, &info.branch, &info.checkout_path),
            is_git: true,
            repo_key: Some(info.repo_key),
            repo_name: Some(info.repo_name),
            branch: Some(info.branch),
            checkout_path: Some(info.checkout_path),
            workspace_id: ws.and_then(|w| w.workspace_id.clone()),
            workspace_label: label,
            tokens: ws.map(|w| w.tokens.clone().unwrap_or_default()),
        });
    }
    let real_cwd = realpath(Path::new(cwd));
    let label = ws
        .and_then(|w| w.label.clone())
        .or_else(|| {
            real_cwd
                .file_name()
                .map(|s| s.to_string_lossy().into_owned())
        })
        .unwrap_or_else(|| "unnamed".to_string());
    Ok(TargetContext {
        entry_key: make_ws_entry_key(&label),
        is_git: false,
        repo_key: None,
        repo_name: None,
        branch: None,
        checkout_path: Some(real_cwd.to_string_lossy().into_owned()),
        workspace_id: ws.and_then(|w| w.workspace_id.clone()),
        workspace_label: Some(label),
        tokens: ws.map(|w| w.tokens.clone().unwrap_or_default()),
    })
}

pub fn resolve_target(
    workspace_arg: Option<&str>,
    cwd_arg: Option<&str>,
) -> Result<TargetContext, String> {
    let workspaces = list_live_workspaces();
    resolve_target_with_workspaces(workspace_arg, cwd_arg, &workspaces)
}

pub fn enrich_entry(mut entry: Entry, index: &WorkspaceIndex<'_>) -> EnrichedEntry {
    let ws = match_workspace_for_entry(&entry, index);
    let checkout = entry.checkout_path.clone();
    let (live_status, agent_status, workspace_id, workspace_label) = if let Some(ws) = ws {
        (
            LiveStatus::Open,
            ws.agent_status
                .clone()
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| "idle".to_string()),
            ws.workspace_id.clone(),
            ws.label.clone().or_else(|| entry.workspace_label.clone()),
        )
    } else if let Some(ref cp) = checkout
        && Path::new(cp).is_dir()
    {
        (
            LiveStatus::ClosedWorktree,
            "closed".to_string(),
            None,
            entry.workspace_label.clone().or_else(|| entry.branch.clone()),
        )
    } else if entry.repo_key.as_deref().is_none_or(str::is_empty) {
        (
            LiveStatus::ClosedWorkspace,
            "closed".to_string(),
            None,
            entry
                .workspace_label
                .clone()
                .or_else(|| Some(entry.entry_key.clone())),
        )
    } else {
        (
            LiveStatus::Removed,
            "removed".to_string(),
            None,
            entry.workspace_label.clone().or_else(|| entry.branch.clone()),
        )
    };
    entry.workspace_label = workspace_label;
    EnrichedEntry {
        entry,
        live_status,
        agent_status,
        workspace_id,
    }
}

pub fn load_all_entries(
    include_archived: bool,
    workspaces: Option<&[LiveWorkspace]>,
) -> Vec<EnrichedEntry> {
    let dir = entries_dir();
    if !dir.exists() {
        return Vec::new();
    }
    let owned_ws;
    let ws_slice = match workspaces {
        Some(ws) => ws,
        None => {
            owned_ws = list_live_workspaces();
            &owned_ws
        }
    };
    let index = index_workspaces(ws_slice);

    let mut paths: Vec<_> = fs::read_dir(&dir)
        .ok()
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| p.extension().and_then(|s| s.to_str()) == Some("json"))
        .collect();
    paths.sort();

    let mut items = Vec::new();
    for path in paths {
        let Ok(raw_text) = fs::read_to_string(&path) else {
            continue;
        };
        let raw = match serde_json::from_str::<Entry>(&raw_text) {
            Ok(entry) => entry,
            Err(err) => {
                eprintln!(
                    "herdr-attachments: warning: skipping corrupt entry {}: {err}",
                    path.display()
                );
                continue;
            }
        };
        if raw.links.is_empty() && raw.summary.is_empty() && note_text_for(&raw).trim().is_empty() {
            continue;
        }
        let enriched = enrich_entry(raw, &index);
        if !include_archived && enriched.live_status == LiveStatus::Removed {
            continue;
        }
        items.push(enriched);
    }

    items.sort_by(|a, b| {
        a.live_status
            .sort_order()
            .cmp(&b.live_status.sort_order())
            .then_with(|| b.entry.updated_at.cmp(&a.entry.updated_at))
    });
    items
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Command;
    use tempfile::TempDir;

    #[test]
    fn sanitize_slug_and_keys() {
        assert_eq!(sanitize_slug("  feat/foo bar! ", 64), "feat-foo-bar");
        assert_eq!(sanitize_slug("...", 64), "unnamed");
        assert_eq!(make_ws_entry_key("top"), "ws__top");
    }

    #[test]
    fn fast_git_branch_reads_repo_worktree_and_detached() {
        let tmp = TempDir::new().unwrap();
        let repo = tmp.path().join("repo");
        let wt = tmp.path().join("wt-feat");
        let git = |args: &[&str]| {
            let status = Command::new("git")
                .args(args)
                .env("GIT_CONFIG_GLOBAL", "/dev/null")
                .env("GIT_CONFIG_SYSTEM", "/dev/null")
                .status()
                .unwrap();
            assert!(status.success());
        };
        git(&["init", "-b", "main", repo.to_str().unwrap()]);
        git(&["-C", repo.to_str().unwrap(), "config", "user.email", "t@e.com"]);
        git(&["-C", repo.to_str().unwrap(), "config", "user.name", "T"]);
        fs::write(repo.join("README.md"), "hi\n").unwrap();
        git(&["-C", repo.to_str().unwrap(), "add", "README.md"]);
        git(&["-C", repo.to_str().unwrap(), "commit", "-m", "init"]);
        git(&[
            "-C",
            repo.to_str().unwrap(),
            "worktree",
            "add",
            "-b",
            "feat",
            wt.to_str().unwrap(),
        ]);

        assert_eq!(fast_git_branch(repo.to_str().unwrap()), "main");
        assert_eq!(fast_git_branch(wt.to_str().unwrap()), "feat");

        git(&["-C", wt.to_str().unwrap(), "checkout", "--detach"]);
        assert_eq!(fast_git_branch(wt.to_str().unwrap()), "");
    }
}
