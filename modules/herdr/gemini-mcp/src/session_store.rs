use std::{
    collections::HashMap,
    path::PathBuf,
    sync::Mutex,
    time::{SystemTime, UNIX_EPOCH},
};

use anyhow::Context;
use rmcp::transport::streamable_http_server::session::store::{
    SessionState, SessionStore, SessionStoreError,
};
use serde::{Deserialize, Serialize};

const SESSION_IDLE_TTL_SECS: u64 = 30 * 86_400;
const MAX_SESSIONS: usize = 256;

#[derive(Serialize, Deserialize)]
struct Entry {
    state: SessionState,
    last_used: u64,
}

pub struct FileSessionStore {
    path: PathBuf,
    sessions: Mutex<HashMap<String, Entry>>,
}

impl FileSessionStore {
    pub fn load_or_init(path: PathBuf) -> anyhow::Result<Self> {
        let sessions = match std::fs::read_to_string(&path) {
            Ok(raw) => serde_json::from_str(&raw).unwrap_or_else(|e| {
                tracing::warn!(
                    "discarding unreadable session store {}: {e}",
                    path.display()
                );
                HashMap::new()
            }),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => HashMap::new(),
            Err(e) => {
                return Err(e)
                    .with_context(|| format!("failed reading session store: {}", path.display()));
            }
        };
        Ok(Self {
            path,
            sessions: Mutex::new(sessions),
        })
    }

    fn update<T>(
        &self,
        f: impl FnOnce(&mut HashMap<String, Entry>) -> T,
    ) -> Result<T, SessionStoreError> {
        let mut sessions = self.sessions.lock().unwrap();
        let out = f(&mut sessions);
        prune(&mut sessions, now_unix());
        crate::oauth::write_state_file(&self.path, &serde_json::to_vec(&*sessions)?)?;
        Ok(out)
    }
}

fn now_unix() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn prune(sessions: &mut HashMap<String, Entry>, now: u64) {
    sessions.retain(|_, e| e.last_used + SESSION_IDLE_TTL_SECS > now);
    if sessions.len() > MAX_SESSIONS {
        let mut by_age: Vec<_> = sessions
            .iter()
            .map(|(k, e)| (e.last_used, k.clone()))
            .collect();
        by_age.sort();
        for (_, id) in by_age.into_iter().take(sessions.len() - MAX_SESSIONS) {
            sessions.remove(&id);
        }
    }
}

#[async_trait::async_trait]
impl SessionStore for FileSessionStore {
    async fn load(&self, session_id: &str) -> Result<Option<SessionState>, SessionStoreError> {
        let now = now_unix();
        self.update(|sessions| {
            let entry = sessions
                .get_mut(session_id)
                .filter(|e| e.last_used + SESSION_IDLE_TTL_SECS > now)?;
            entry.last_used = now;
            Some(entry.state.clone())
        })
    }

    async fn store(&self, session_id: &str, state: &SessionState) -> Result<(), SessionStoreError> {
        let entry = Entry {
            state: state.clone(),
            last_used: now_unix(),
        };
        self.update(|sessions| {
            sessions.insert(session_id.to_string(), entry);
        })
    }

    async fn delete(&self, session_id: &str) -> Result<(), SessionStoreError> {
        self.update(|sessions| {
            sessions.remove(session_id);
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state() -> SessionState {
        serde_json::from_value(serde_json::json!({
            "initialize_params": {
                "protocolVersion": "2025-11-25",
                "capabilities": {},
                "clientInfo": { "name": "t", "version": "0" }
            }
        }))
        .unwrap()
    }

    #[test]
    fn prune_drops_idle_and_oldest_beyond_cap() {
        let now = 10 * SESSION_IDLE_TTL_SECS;
        let mut sessions: HashMap<String, Entry> = (0..MAX_SESSIONS + 2)
            .map(|i| {
                (
                    format!("s{i}"),
                    Entry {
                        state: state(),
                        last_used: now - i as u64,
                    },
                )
            })
            .collect();
        sessions.insert(
            "idle".into(),
            Entry {
                state: state(),
                last_used: now - SESSION_IDLE_TTL_SECS,
            },
        );
        prune(&mut sessions, now);
        assert_eq!(sessions.len(), MAX_SESSIONS);
        assert!(!sessions.contains_key("idle"));
        assert!(sessions.contains_key("s0"));
        assert!(!sessions.contains_key(&format!("s{}", MAX_SESSIONS + 1)));
    }

    #[tokio::test]
    async fn file_is_private_and_survives_reload() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("herdr-mcp-sessfile-{}", std::process::id()));
        let path = dir.join("sessions.json");
        let store = FileSessionStore::load_or_init(path.clone()).unwrap();
        store.store("a", &state()).await.unwrap();
        store.store("b", &state()).await.unwrap();
        store.delete("b").await.unwrap();
        assert_eq!(
            std::fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o600
        );
        let reloaded = FileSessionStore::load_or_init(path).unwrap();
        assert!(reloaded.load("a").await.unwrap().is_some());
        assert!(reloaded.load("b").await.unwrap().is_none());
        let _ = std::fs::remove_dir_all(dir);
    }
}
