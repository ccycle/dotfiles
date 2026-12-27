use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use chrono::{SecondsFormat, Utc};
use rusqlite::{Connection, TransactionBehavior, params};
use serde_json::{Value, json};

use crate::event::{Body, By, Event};
use crate::fold::State;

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
    rows.map(|row| {
        let [id, ts, by, kind, body]: [String; 5] =
            row.map_err(sql)?.try_into().expect("five columns");
        let parse = |e: serde_json::Error| format!("event {id}: {e}");
        let by: By = serde_json::from_value(Value::String(by)).map_err(parse)?;
        let body: Value = serde_json::from_str(&body).map_err(parse)?;
        let body: Body =
            serde_json::from_value(json!({"kind": kind, "body": body})).map_err(parse)?;
        Ok(Event { id, ts, by, body })
    })
    .collect()
}

impl Store {
    pub fn open(path: &Path) -> Result<Store, String> {
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        }
        let connection = Connection::open(path).map_err(sql)?;
        connection
            .busy_timeout(Duration::from_secs(10))
            .map_err(sql)?;
        connection
            .pragma_update(None, "journal_mode", "WAL")
            .map_err(sql)?;
        connection.execute_batch(SCHEMA).map_err(sql)?;
        Ok(Store(connection))
    }

    pub fn events(&self) -> Result<Vec<Event>, String> {
        read(&self.0)
    }

    pub fn append(&mut self, by: By, body: Body) -> Result<String, String> {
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
        State::fold(&read(&transaction)?)?.apply(&event)?;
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
        Ok(event.id)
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
            .unwrap();
        let unknown = Body::WorktreeObserved {
            task: "nope".into(),
            present: true,
        };
        assert!(store.append(By::Ingest, unknown).is_err());

        let events = Store::open(&path).unwrap().events().unwrap();
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].id, task);
        for statement in ["UPDATE events SET by = 'agent'", "DELETE FROM events"] {
            let error = store.0.execute(statement, []).unwrap_err().to_string();
            assert!(error.contains("append-only"), "{error}");
        }
        fs::remove_dir_all(dir).unwrap();
    }
}
