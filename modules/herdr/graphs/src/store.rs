use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::thread;
use std::time::{Duration, Instant};

use chrono::{SecondsFormat, Utc};
use rusqlite::{Connection, ErrorCode, TransactionBehavior, params};
use serde_json::{Value, json};

use crate::event::{Body, By, Event};
use crate::fold::State;

const BUSY_TIMEOUT: Duration = Duration::from_secs(10);

const RETIRED_KINDS: [&str; 2] = ["request_opened", "request_resolved"];

const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS events (
    id TEXT PRIMARY KEY, ts TEXT NOT NULL, by TEXT NOT NULL, kind TEXT NOT NULL, body TEXT NOT NULL
);
CREATE TRIGGER IF NOT EXISTS events_no_update BEFORE UPDATE ON events
BEGIN SELECT RAISE(ABORT, 'events are append-only'); END;
CREATE TRIGGER IF NOT EXISTS events_no_delete BEFORE DELETE ON events
BEGIN SELECT RAISE(ABORT, 'events are append-only'); END;
";

pub fn database_path() -> Result<PathBuf, String> {
    let set = |name| {
        env::var_os(name)
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
    };
    let base = match set("XDG_STATE_HOME") {
        Some(dir) => dir,
        None => set("HOME")
            .ok_or("neither XDG_STATE_HOME nor HOME is set")?
            .join(".local/state"),
    };
    Ok(base.join("herdr-graphs/events.db"))
}

pub struct Store(Connection);

// SQLite may report busy without invoking the busy handler: https://sqlite.org/c3ref/busy_handler.html
fn enter_wal(connection: &Connection) -> Result<(), String> {
    let deadline = Instant::now() + BUSY_TIMEOUT;
    loop {
        match connection.pragma_update(None, "journal_mode", "WAL") {
            Err(e)
                if e.sqlite_error_code() == Some(ErrorCode::DatabaseBusy)
                    && Instant::now() < deadline =>
            {
                thread::sleep(Duration::from_millis(10));
            }
            result => return result.map_err(sql),
        }
    }
}

fn sql(error: rusqlite::Error) -> String {
    format!("event database: {error}")
}

fn read(connection: &Connection) -> Result<Vec<Event>, String> {
    let mut statement = connection
        .prepare("SELECT id, ts, by, kind, body FROM events ORDER BY rowid")
        .map_err(sql)?;
    let rows = statement
        .query_map([], |row| {
            (0..5)
                .map(|i| row.get::<_, String>(i))
                .collect::<Result<Vec<_>, _>>()
        })
        .map_err(sql)?;
    rows.filter_map(|row| {
        let [id, ts, by, kind, body]: [String; 5] = match row {
            Ok(row) => row.try_into().expect("five columns"),
            Err(e) => return Some(Err(sql(e))),
        };
        if RETIRED_KINDS.contains(&kind.as_str()) {
            return None;
        }
        let parse = |e: serde_json::Error| format!("event {id}: {e}");
        let event = || {
            let by: By = serde_json::from_value(Value::String(by)).map_err(parse)?;
            let body: Value = serde_json::from_str(&body).map_err(parse)?;
            let body: Body =
                serde_json::from_value(json!({"kind": kind, "body": body})).map_err(parse)?;
            Ok(Event {
                id: id.clone(),
                ts,
                by,
                body,
            })
        };
        Some(event())
    })
    .collect()
}

impl Store {
    pub fn open(path: &Path) -> Result<Store, String> {
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        }
        let connection = Connection::open(path).map_err(sql)?;
        connection.busy_timeout(BUSY_TIMEOUT).map_err(sql)?;
        enter_wal(&connection)?;
        connection.execute_batch(SCHEMA).map_err(sql)?;
        Ok(Store(connection))
    }

    pub fn events(&self) -> Result<Vec<Event>, String> {
        read(&self.0)
    }

    pub fn append(&mut self, by: By, body: Body) -> Result<Option<String>, String> {
        let transaction = self
            .0
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(sql)?;
        let event = Event {
            id: ulid::Ulid::new().to_string(),
            ts: Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true),
            by,
            body,
        };
        let mut state = State::fold(&read(&transaction)?)?;
        if !state.is_news(&event.body) {
            return Ok(None);
        }
        state.apply(&event)?;
        let tagged = serde_json::to_value(&event.body).map_err(|e| e.to_string())?;
        let by = serde_json::to_value(event.by).map_err(|e| e.to_string())?;
        transaction
            .execute(
                "INSERT INTO events VALUES (?1, ?2, ?3, ?4, ?5)",
                params![
                    event.id,
                    event.ts,
                    by.as_str(),
                    tagged["kind"].as_str(),
                    tagged["body"].to_string()
                ],
            )
            .map_err(sql)?;
        transaction.commit().map_err(sql)?;
        Ok(Some(event.id))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::event::{Criterion, Links};

    #[test]
    fn appends_persist_reject_bad_references_and_cannot_be_rewritten() {
        let dir = env::temp_dir().join(format!("herdr-graphs-test-{}", ulid::Ulid::new()));
        let path = dir.join("events.db");
        let mut store = Store::open(&path).unwrap();
        let task = store
            .append(
                By::Human,
                Body::TaskCreated {
                    title: "t".into(),
                    deps: vec![],
                    done_when: vec![Criterion {
                        text: "c".into(),
                        check: None,
                    }],
                    links: Links::default(),
                },
            )
            .unwrap()
            .unwrap();
        let present = || Body::WorktreeObserved {
            task: task.clone(),
            present: true,
        };
        assert!(store.append(By::Ingest, present()).unwrap().is_some());
        assert!(store.append(By::Ingest, present()).unwrap().is_none());
        let unknown = Body::WorktreeObserved {
            task: "nope".into(),
            present: true,
        };
        assert!(store.append(By::Ingest, unknown).is_err());

        let events = Store::open(&path).unwrap().events().unwrap();
        assert_eq!(events.len(), 2);
        assert_eq!(events[0].id, task);
        for statement in ["UPDATE events SET by = 'agent'", "DELETE FROM events"] {
            let error = store.0.execute(statement, []).unwrap_err().to_string();
            assert!(error.contains("append-only"), "{error}");
        }
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn stored_request_events_are_ignored() {
        let dir = env::temp_dir().join(format!("herdr-graphs-retired-{}", ulid::Ulid::new()));
        let path = dir.join("events.db");
        let mut store = Store::open(&path).unwrap();
        let task = store
            .append(
                By::Human,
                Body::TaskCreated {
                    title: "t".into(),
                    deps: vec![],
                    done_when: vec![Criterion {
                        text: "c".into(),
                        check: None,
                    }],
                    links: Links::default(),
                },
            )
            .unwrap()
            .unwrap();
        let opened =
            json!({"task": task, "request_kind": "review", "ask": "look", "close_when": "done"});
        let resolved = json!({"request": "r1", "resolution": "dropped"});
        for (id, kind, body) in [
            ("r1", "request_opened", opened),
            ("r2", "request_resolved", resolved),
        ] {
            store
                .0
                .execute(
                    "INSERT INTO events VALUES (?1, 't', 'agent', ?2, ?3)",
                    params![id, kind, body.to_string()],
                )
                .unwrap();
        }
        let events = store.events().unwrap();
        assert_eq!(events.len(), 1);
        assert!(State::fold(&events).unwrap().nodes().len() > 1);
        assert!(
            store
                .append(By::Human, Body::Acked { task })
                .unwrap()
                .is_some()
        );
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn concurrent_first_opens_all_succeed() {
        for _ in 0..50 {
            let dir = env::temp_dir().join(format!("herdr-graphs-race-{}", ulid::Ulid::new()));
            let path = dir.join("events.db");
            std::thread::scope(|scope| {
                let opens: Vec<_> = (0..8)
                    .map(|_| scope.spawn(|| Store::open(&path).map(drop)))
                    .collect();
                for open in opens {
                    open.join().unwrap().unwrap();
                }
            });
            fs::remove_dir_all(dir).unwrap();
        }
    }
}
