use std::collections::BTreeMap;
use std::env;
use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::os::fd::AsRawFd;
use std::path::{Component, Path, PathBuf};

use chrono::{Local, SecondsFormat};
use tempfile::Builder;

use crate::model::{Entry, SCHEMA_VERSION, TargetContext};

pub fn state_root() -> PathBuf {
    if let Ok(override_dir) = env::var("HERDR_ATTACHMENTS_STATE_DIR")
        && !override_dir.is_empty()
    {
        return PathBuf::from(override_dir);
    }
    let xdg = env::var("XDG_STATE_HOME").ok().filter(|v| !v.is_empty());
    let base = match xdg {
        Some(dir) => PathBuf::from(dir),
        None => {
            let home = env::var("HOME").unwrap_or_else(|_| ".".to_string());
            PathBuf::from(home).join(".local").join("state")
        }
    };
    base.join("herdr-attachments")
}

pub fn entries_dir() -> PathBuf {
    state_root().join("entries")
}

pub fn notes_dir() -> PathBuf {
    state_root().join("notes")
}

pub fn locks_dir() -> PathBuf {
    state_root().join("locks")
}

pub fn entry_path(entry_key: &str) -> PathBuf {
    entries_dir().join(format!("{entry_key}.json"))
}

pub fn note_path(entry_key: &str) -> PathBuf {
    notes_dir().join(format!("{entry_key}.md"))
}

pub fn resolve_note_path(entry: &Entry) -> Option<PathBuf> {
    if let Some(nf) = entry.note_file.as_deref().filter(|s| !s.is_empty()) {
        let recorded = PathBuf::from(nf);
        if recorded.exists() {
            return Some(recorded);
        }
    }
    let standard = note_path(&entry.entry_key);
    standard.exists().then_some(standard)
}

pub fn now_iso() -> String {
    Local::now().to_rfc3339_opts(SecondsFormat::Secs, false)
}

pub fn realpath(path: &Path) -> PathBuf {
    if let Ok(canon) = fs::canonicalize(path) {
        return canon;
    }
    let abs = if path.is_absolute() {
        path.to_path_buf()
    } else {
        env::current_dir()
            .unwrap_or_else(|_| PathBuf::from("."))
            .join(path)
    };
    let mut normalized = PathBuf::new();
    for comp in abs.components() {
        match comp {
            Component::CurDir => {}
            Component::ParentDir => {
                normalized.pop();
            }
            other => normalized.push(other),
        }
    }
    let mut tail = Vec::new();
    let mut cur = normalized.as_path();
    while let Some(parent) = cur.parent() {
        if let Ok(canon) = fs::canonicalize(cur) {
            let mut out = canon;
            for seg in tail.into_iter().rev() {
                out.push(seg);
            }
            return out;
        }
        if let Some(name) = cur.file_name() {
            tail.push(name.to_os_string());
        }
        cur = parent;
    }
    normalized
}

pub fn realpath_str(path: &str) -> String {
    realpath(Path::new(path)).to_string_lossy().into_owned()
}

pub struct EntryLock {
    file: File,
}

impl Drop for EntryLock {
    fn drop(&mut self) {
        unsafe {
            libc::flock(self.file.as_raw_fd(), libc::LOCK_UN);
        }
    }
}

pub fn lock_entry(entry_key: &str) -> Result<EntryLock, String> {
    let dir = locks_dir();
    fs::create_dir_all(&dir).map_err(|e| format!("failed to create locks dir: {e}"))?;
    let lock_file = dir.join(format!("{entry_key}.lock"));
    let file = OpenOptions::new()
        .create(true)
        .append(true)
        .open(&lock_file)
        .map_err(|e| format!("failed to open lock file: {e}"))?;
    let rc = unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX) };
    if rc != 0 {
        return Err(format!(
            "failed to lock entry {entry_key}: {}",
            std::io::Error::last_os_error()
        ));
    }
    Ok(EntryLock { file })
}

pub fn default_entry(ctx: &TargetContext) -> Entry {
    Entry {
        schema_version: SCHEMA_VERSION,
        entry_key: ctx.entry_key.clone(),
        repo_key: ctx.repo_key.clone(),
        repo_name: ctx.repo_name.clone(),
        branch: ctx.branch.clone(),
        checkout_path: ctx.checkout_path.clone(),
        workspace_label: ctx.workspace_label.clone(),
        summary: String::new(),
        links: Vec::new(),
        note_file: None,
        last_pr_sync_at: None,
        updated_at: now_iso(),
        extra: BTreeMap::new(),
    }
}

fn apply_ctx(entry: &mut Entry, entry_key: &str, ctx: &TargetContext) {
    if let Some(ref v) = ctx.repo_key
        && !v.is_empty()
    {
        entry.repo_key = Some(v.clone());
    }
    if let Some(ref v) = ctx.repo_name
        && !v.is_empty()
    {
        entry.repo_name = Some(v.clone());
    }
    if let Some(ref v) = ctx.branch
        && !v.is_empty()
    {
        entry.branch = Some(v.clone());
    }
    if let Some(ref v) = ctx.checkout_path
        && !v.is_empty()
    {
        entry.checkout_path = Some(v.clone());
    }
    if let Some(ref v) = ctx.workspace_label
        && !v.is_empty()
    {
        entry.workspace_label = Some(v.clone());
    }
    entry.entry_key = entry_key.to_string();
}

pub fn load_entry_strict(
    entry_key: &str,
    ctx: Option<&TargetContext>,
) -> Result<Option<Entry>, String> {
    let path = entry_path(entry_key);
    let mut data = if path.exists() {
        let raw = fs::read_to_string(&path)
            .map_err(|e| format!("failed to read {}: {e}", path.display()))?;
        let entry: Entry = serde_json::from_str(&raw)
            .map_err(|e| format!("corrupt entry JSON in {}: {e}", path.display()))?;
        Some(entry)
    } else {
        ctx.map(default_entry)
    };
    if let (Some(entry), Some(ctx)) = (data.as_mut(), ctx) {
        apply_ctx(entry, entry_key, ctx);
    }
    Ok(data)
}

pub fn load_entry(entry_key: &str, ctx: Option<&TargetContext>) -> Option<Entry> {
    match load_entry_strict(entry_key, ctx) {
        Ok(entry) => entry,
        Err(err) => {
            eprintln!("herdr-attachments: warning: {err}");
            None
        }
    }
}

pub fn save_entry(entry: &mut Entry) -> Result<(), String> {
    let dir = entries_dir();
    fs::create_dir_all(&dir).map_err(|e| format!("failed to create entries dir: {e}"))?;
    entry.updated_at = now_iso();
    let target = entry_path(&entry.entry_key);
    let mut payload = serde_json::to_string_pretty(entry)
        .map_err(|e| format!("failed to serialize entry: {e}"))?;
    payload.push('\n');

    let mut tmp = Builder::new()
        .prefix(".tmp-")
        .suffix(".json")
        .tempfile_in(&dir)
        .map_err(|e| format!("failed to create temp file: {e}"))?;
    tmp.write_all(payload.as_bytes())
        .map_err(|e| format!("failed to write temp file: {e}"))?;
    tmp.persist(&target)
        .map_err(|e| format!("failed to persist entry file: {e}"))?;
    Ok(())
}

pub fn note_text_for(entry: &Entry) -> String {
    let Some(path) = resolve_note_path(entry) else {
        return String::new();
    };
    fs::read_to_string(path).unwrap_or_default()
}
