use std::collections::{BTreeMap, BTreeSet};
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::thread;
use std::time::{Duration, Instant};

use chrono::{SecondsFormat, Utc};
use rusqlite::{Connection, ErrorCode, OptionalExtension, Transaction, TransactionBehavior, params};
use serde_json::{Value, json};

use crate::model::*;

const BUSY_TIMEOUT: Duration = Duration::from_secs(10);
pub const MAX_EVENTS: i64 = 2000;

const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS issues (
    id TEXT PRIMARY KEY,
    title TEXT NOT NULL,
    description TEXT,
    requester_type TEXT NOT NULL CHECK (requester_type IN ('human', 'agent')),
    requester_harness TEXT,
    requester_model TEXT,
    requester_session_id TEXT,
    parent_id TEXT REFERENCES issues(id),
    priority TEXT NOT NULL DEFAULT 'p2' CHECK (priority IN ('p0', 'p1', 'p2', 'p3')),
    due_date TEXT,
    worktree_path TEXT,
    repository TEXT,
    branch TEXT,
    pull_request_url TEXT,
    workspace_id TEXT,
    pull_request_status TEXT CHECK (pull_request_status IN ('open', 'merged', 'closed')),
    worktree_present INTEGER CHECK (worktree_present IN (0, 1)),
    deferred INTEGER NOT NULL DEFAULT 0 CHECK (deferred IN (0, 1)),
    started INTEGER NOT NULL DEFAULT 0 CHECK (started IN (0, 1)),
    closed INTEGER NOT NULL DEFAULT 0 CHECK (closed IN (0, 1)),
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS issue_dependencies (
    issue_id TEXT NOT NULL REFERENCES issues(id) ON DELETE CASCADE,
    blocker_id TEXT NOT NULL REFERENCES issues(id) ON DELETE CASCADE,
    PRIMARY KEY (issue_id, blocker_id),
    CHECK (issue_id != blocker_id)
);

CREATE TABLE IF NOT EXISTS issue_checks (
    id TEXT PRIMARY KEY,
    issue_id TEXT NOT NULL REFERENCES issues(id) ON DELETE CASCADE,
    position INTEGER NOT NULL,
    description TEXT NOT NULL,
    gate_type TEXT NOT NULL CHECK (gate_type IN ('command', 'human', 'agent')),
    command TEXT,
    outcome TEXT CHECK (outcome IN ('passed', 'failed', 'inconclusive')),
    UNIQUE (issue_id, position),
    CHECK ((gate_type = 'command') = (command IS NOT NULL))
);

CREATE TABLE IF NOT EXISTS issue_sessions (
    issue_id TEXT NOT NULL REFERENCES issues(id) ON DELETE CASCADE,
    harness TEXT NOT NULL,
    model TEXT NOT NULL DEFAULT '',
    session_id TEXT NOT NULL DEFAULT '',
    attached_at TEXT NOT NULL,
    PRIMARY KEY (issue_id, harness, model, session_id)
);

CREATE TABLE IF NOT EXISTS issue_questions (
    id TEXT PRIMARY KEY,
    issue_id TEXT NOT NULL REFERENCES issues(id) ON DELETE CASCADE,
    prompt TEXT NOT NULL,
    answer TEXT,
    asked_at TEXT NOT NULL,
    answered_at TEXT
);

CREATE TABLE IF NOT EXISTS issue_runners (
    issue_id TEXT NOT NULL REFERENCES issues(id) ON DELETE CASCADE,
    slot_id TEXT NOT NULL,
    status TEXT NOT NULL CHECK (status IN ('idle', 'working', 'blocked', 'done', 'unknown')),
    updated_at TEXT NOT NULL,
    PRIMARY KEY (issue_id, slot_id)
);

CREATE TABLE IF NOT EXISTS issue_attempts (
    id TEXT PRIMARY KEY,
    issue_id TEXT NOT NULL REFERENCES issues(id) ON DELETE CASCADE,
    slot_id TEXT NOT NULL,
    agent TEXT,
    trigger TEXT NOT NULL CHECK (trigger IN ('initial', 'rework', 'follow_up')),
    started_at TEXT NOT NULL,
    ended_at TEXT,
    outcome TEXT
);

CREATE TABLE IF NOT EXISTS issue_hypotheses (
    id TEXT PRIMARY KEY,
    issue_id TEXT NOT NULL REFERENCES issues(id) ON DELETE CASCADE,
    attempt_id TEXT NOT NULL REFERENCES issue_attempts(id) ON DELETE CASCADE,
    statement TEXT NOT NULL,
    status TEXT NOT NULL DEFAULT 'open' CHECK (status IN ('open', 'supported', 'refuted', 'inconclusive')),
    created_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS verifications (
    id TEXT PRIMARY KEY,
    target_type TEXT NOT NULL CHECK (target_type IN ('check', 'hypothesis')),
    target_id TEXT NOT NULL,
    method TEXT NOT NULL,
    evidence TEXT NOT NULL,
    tier TEXT NOT NULL CHECK (tier IN ('verified', 'reported', 'heuristic', 'asserted')),
    outcome TEXT NOT NULL CHECK (outcome IN ('passed', 'failed', 'inconclusive')),
    reason TEXT,
    created_at TEXT NOT NULL,
    CHECK ((outcome = 'inconclusive') = (reason IS NOT NULL))
);

CREATE TABLE IF NOT EXISTS events (
    seq INTEGER PRIMARY KEY AUTOINCREMENT,
    id TEXT NOT NULL UNIQUE,
    issue_id TEXT,
    actor TEXT NOT NULL CHECK (actor IN ('human', 'agent', 'observer')),
    kind TEXT NOT NULL,
    payload TEXT NOT NULL,
    created_at TEXT NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_events_issue ON events(issue_id);

CREATE TABLE IF NOT EXISTS plugin_dispatches (
    scope TEXT NOT NULL,
    dispatch_key TEXT NOT NULL,
    dispatched_at TEXT NOT NULL,
    PRIMARY KEY (scope, dispatch_key)
);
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
    Ok(base.join("daglite/daglite.db"))
}

pub struct Store(Connection);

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
    format!("database: {error}")
}

fn now_iso() -> String {
    Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true)
}

fn new_id() -> String {
    ulid::Ulid::new().to_string()
}

fn non_empty(s: String) -> Option<String> {
    (!s.is_empty()).then_some(s)
}

fn ensure_issue_exists(tx: &Transaction, issue_id: &str) -> Result<(), String> {
    let exists: Option<i64> = tx
        .query_row("SELECT 1 FROM issues WHERE id = ?1", [issue_id], |r| {
            r.get(0)
        })
        .optional()
        .map_err(sql)?;
    if exists.is_none() {
        return Err(format!("unknown issue {issue_id}"));
    }
    Ok(())
}

fn check_parent_cycle(tx: &Transaction, issue_id: &str, new_parent: &str) -> Result<(), String> {
    ensure_issue_exists(tx, new_parent)?;
    let mut cur = Some(new_parent.to_string());
    let mut seen = BTreeSet::new();
    while let Some(id) = cur {
        if id == issue_id {
            return Err(format!(
                "parent {new_parent} would make {issue_id} its own ancestor"
            ));
        }
        if !seen.insert(id.clone()) {
            break;
        }
        cur = tx
            .query_row("SELECT parent_id FROM issues WHERE id = ?1", [&id], |r| {
                r.get(0)
            })
            .optional()
            .map_err(sql)?
            .flatten();
    }
    Ok(())
}

fn check_blocker_cycle(tx: &Transaction, issue_id: &str, blocker_id: &str) -> Result<(), String> {
    ensure_issue_exists(tx, blocker_id)?;
    let mut queue = vec![blocker_id.to_string()];
    let mut seen = BTreeSet::new();
    while let Some(id) = queue.pop() {
        if id == issue_id {
            return Err(format!(
                "{blocker_id} blocking {issue_id} would form a cycle"
            ));
        }
        if !seen.insert(id.clone()) {
            continue;
        }
        let mut stmt = tx
            .prepare("SELECT blocker_id FROM issue_dependencies WHERE issue_id = ?1")
            .map_err(sql)?;
        let rows = stmt
            .query_map([&id], |r| r.get::<_, String>(0))
            .map_err(sql)?;
        for row in rows {
            queue.push(row.map_err(sql)?);
        }
    }
    Ok(())
}

fn record_event(
    tx: &Transaction,
    issue_id: Option<&str>,
    actor: Actor,
    kind: &str,
    payload: Value,
    created_at: &str,
) -> Result<String, String> {
    let event_id = new_id();
    tx.execute(
        "INSERT INTO events (id, issue_id, actor, kind, payload, created_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        params![
            event_id,
            issue_id,
            word(actor),
            kind,
            payload.to_string(),
            created_at
        ],
    )
    .map_err(sql)?;
    tx.execute(
        "DELETE FROM events WHERE seq <= (SELECT seq FROM events ORDER BY seq DESC LIMIT 1 OFFSET ?1)",
        [MAX_EVENTS],
    )
    .map_err(sql)?;
    Ok(event_id)
}

impl Store {
    pub fn open(path: &Path) -> Result<Store, String> {
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        }
        let connection = Connection::open(path).map_err(sql)?;
        connection.busy_timeout(BUSY_TIMEOUT).map_err(sql)?;
        connection
            .pragma_update(None, "foreign_keys", "ON")
            .map_err(sql)?;
        enter_wal(&connection)?;
        connection.execute_batch(SCHEMA).map_err(sql)?;
        Ok(Store(connection))
    }

    pub fn snapshot(&self) -> Result<Snapshot, String> {
        let mut snap = Snapshot::default();

        // 1. issues
        {
            let mut stmt = self
                .0
                .prepare(
                    "SELECT id, title, description, requester_type, requester_harness,
                            requester_model, requester_session_id, parent_id, priority,
                            due_date, worktree_path, repository, branch, pull_request_url,
                            workspace_id, pull_request_status, worktree_present, deferred,
                            started, closed, created_at, updated_at
                     FROM issues ORDER BY id",
                )
                .map_err(sql)?;
            let rows = stmt
                .query_map([], |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, Option<String>>(2)?,
                        row.get::<_, String>(3)?,
                        row.get::<_, Option<String>>(4)?,
                        row.get::<_, Option<String>>(5)?,
                        row.get::<_, Option<String>>(6)?,
                        row.get::<_, Option<String>>(7)?,
                        row.get::<_, String>(8)?,
                        row.get::<_, Option<String>>(9)?,
                        row.get::<_, Option<String>>(10)?,
                        row.get::<_, Option<String>>(11)?,
                        row.get::<_, Option<String>>(12)?,
                        row.get::<_, Option<String>>(13)?,
                        row.get::<_, Option<String>>(14)?,
                        row.get::<_, Option<String>>(15)?,
                        row.get::<_, Option<i64>>(16)?,
                        row.get::<_, i64>(17)?,
                        row.get::<_, i64>(18)?,
                        row.get::<_, i64>(19)?,
                        row.get::<_, String>(20)?,
                        row.get::<_, String>(21)?,
                    ))
                })
                .map_err(sql)?;

            for row in rows {
                let (
                    id,
                    title,
                    description,
                    req_type,
                    req_harness,
                    req_model,
                    req_session,
                    parent_id,
                    priority,
                    due_date,
                    worktree_path,
                    repository,
                    branch,
                    pull_request_url,
                    workspace_id,
                    pr_status,
                    worktree_present,
                    deferred,
                    started,
                    closed,
                    created_at,
                    updated_at,
                ) = row.map_err(sql)?;
                let requested_by = match req_type.as_str() {
                    "human" => Requester::Human,
                    "agent" => Requester::Agent(Session {
                        harness: req_harness.unwrap_or_default(),
                        model: req_model,
                        session_id: req_session,
                    }),
                    other => return Err(format!("unknown requester_type: {other}")),
                };
                let priority: Priority = parse_word(&priority)?;
                let pull_request_status = pr_status
                    .as_deref()
                    .map(parse_word::<PullRequestStatus>)
                    .transpose()?;
                snap.issues.insert(
                    id.clone(),
                    Issue {
                        id,
                        title,
                        description,
                        requested_by,
                        parent_id,
                        blocked_by: Vec::new(),
                        priority,
                        due_date,
                        checks: Vec::new(),
                        sessions: Vec::new(),
                        worktree_path,
                        links: ExternalLinks {
                            repository,
                            branch,
                            pull_request: pull_request_url,
                            workspace: workspace_id,
                        },
                        pull_request_status,
                        worktree_present: worktree_present.map(|v| v != 0),
                        runners: BTreeMap::new(),
                        deferred: deferred != 0,
                        started: started != 0,
                        closed: closed != 0,
                        created_at,
                        updated_at,
                    },
                );
            }
        }

        // 2. issue_dependencies
        {
            let mut stmt = self
                .0
                .prepare("SELECT issue_id, blocker_id FROM issue_dependencies ORDER BY issue_id, blocker_id")
                .map_err(sql)?;
            let rows = stmt
                .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))
                .map_err(sql)?;
            for row in rows {
                let (issue_id, blocker_id) = row.map_err(sql)?;
                if let Some(issue) = snap.issues.get_mut(&issue_id) {
                    issue.blocked_by.push(blocker_id);
                }
            }
        }

        // 3. issue_checks
        {
            let mut stmt = self
                .0
                .prepare(
                    "SELECT id, issue_id, description, gate_type, command, outcome
                     FROM issue_checks ORDER BY issue_id, position",
                )
                .map_err(sql)?;
            let rows = stmt
                .query_map([], |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, String>(2)?,
                        r.get::<_, String>(3)?,
                        r.get::<_, Option<String>>(4)?,
                        r.get::<_, Option<String>>(5)?,
                    ))
                })
                .map_err(sql)?;
            for row in rows {
                let (id, issue_id, description, gate_type, command, outcome) = row.map_err(sql)?;
                let gate = CheckGate::from_parts(&gate_type, command)?;
                let outcome = outcome
                    .as_deref()
                    .map(parse_word::<CheckOutcome>)
                    .transpose()?;
                if let Some(issue) = snap.issues.get_mut(&issue_id) {
                    issue.checks.push(Check {
                        id,
                        description,
                        gate,
                        outcome,
                    });
                }
            }
        }

        // 4. issue_sessions
        {
            let mut stmt = self
                .0
                .prepare(
                    "SELECT issue_id, harness, model, session_id
                     FROM issue_sessions ORDER BY attached_at, harness",
                )
                .map_err(sql)?;
            let rows = stmt
                .query_map([], |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, String>(2)?,
                        r.get::<_, String>(3)?,
                    ))
                })
                .map_err(sql)?;
            for row in rows {
                let (issue_id, harness, model, session_id) = row.map_err(sql)?;
                if let Some(issue) = snap.issues.get_mut(&issue_id) {
                    issue.sessions.push(Session {
                        harness,
                        model: non_empty(model),
                        session_id: non_empty(session_id),
                    });
                }
            }
        }

        // 5. issue_runners
        {
            let mut stmt = self
                .0
                .prepare("SELECT issue_id, slot_id, status FROM issue_runners")
                .map_err(sql)?;
            let rows = stmt
                .query_map([], |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, String>(2)?,
                    ))
                })
                .map_err(sql)?;
            for row in rows {
                let (issue_id, slot_id, status) = row.map_err(sql)?;
                let status: RunnerStatus = parse_word(&status)?;
                if let Some(issue) = snap.issues.get_mut(&issue_id) {
                    issue.runners.insert(slot_id, status);
                }
            }
        }

        // 6. issue_questions
        {
            let mut stmt = self
                .0
                .prepare(
                    "SELECT id, issue_id, prompt, answer, asked_at, answered_at
                     FROM issue_questions ORDER BY id",
                )
                .map_err(sql)?;
            let rows = stmt
                .query_map([], |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, String>(2)?,
                        r.get::<_, Option<String>>(3)?,
                        r.get::<_, String>(4)?,
                        r.get::<_, Option<String>>(5)?,
                    ))
                })
                .map_err(sql)?;
            for row in rows {
                let (id, issue_id, prompt, answer, asked_at, answered_at) = row.map_err(sql)?;
                snap.questions.insert(
                    id.clone(),
                    Question {
                        id,
                        issue_id,
                        prompt,
                        answer,
                        asked_at,
                        answered_at,
                    },
                );
            }
        }

        // 7. issue_attempts
        {
            let mut stmt = self
                .0
                .prepare(
                    "SELECT id, issue_id, slot_id, agent, trigger, started_at, ended_at, outcome
                     FROM issue_attempts ORDER BY id",
                )
                .map_err(sql)?;
            let rows = stmt
                .query_map([], |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, String>(2)?,
                        r.get::<_, Option<String>>(3)?,
                        r.get::<_, String>(4)?,
                        r.get::<_, String>(5)?,
                        r.get::<_, Option<String>>(6)?,
                        r.get::<_, Option<String>>(7)?,
                    ))
                })
                .map_err(sql)?;
            for row in rows {
                let (id, issue_id, slot_id, agent, trigger, started_at, ended_at, outcome) =
                    row.map_err(sql)?;
                snap.attempts.insert(
                    id.clone(),
                    Attempt {
                        id,
                        issue_id,
                        slot_id,
                        agent,
                        trigger: parse_word(&trigger)?,
                        started_at,
                        ended_at,
                        outcome,
                    },
                );
            }
        }

        // 8. issue_hypotheses
        {
            let mut stmt = self
                .0
                .prepare(
                    "SELECT id, issue_id, attempt_id, statement, status
                     FROM issue_hypotheses ORDER BY id",
                )
                .map_err(sql)?;
            let rows = stmt
                .query_map([], |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, String>(2)?,
                        r.get::<_, String>(3)?,
                        r.get::<_, String>(4)?,
                    ))
                })
                .map_err(sql)?;
            for row in rows {
                let (id, issue_id, attempt_id, statement, status) = row.map_err(sql)?;
                snap.hypotheses.insert(
                    id.clone(),
                    Hypothesis {
                        id,
                        issue_id,
                        attempt_id,
                        statement,
                        status: parse_word(&status)?,
                    },
                );
            }
        }

        // 9. verifications
        {
            let mut stmt = self
                .0
                .prepare(
                    "SELECT id, target_type, target_id, method, evidence, tier, outcome, reason, created_at
                     FROM verifications ORDER BY id",
                )
                .map_err(sql)?;
            let rows = stmt
                .query_map([], |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, String>(2)?,
                        r.get::<_, String>(3)?,
                        r.get::<_, String>(4)?,
                        r.get::<_, String>(5)?,
                        r.get::<_, String>(6)?,
                        r.get::<_, Option<String>>(7)?,
                        r.get::<_, String>(8)?,
                    ))
                })
                .map_err(sql)?;
            for row in rows {
                let (
                    id,
                    target_type,
                    target_id,
                    method,
                    evidence,
                    tier,
                    outcome,
                    reason,
                    created_at,
                ) = row.map_err(sql)?;
                let target = match target_type.as_str() {
                    "check" => VerificationTarget::Check(target_id),
                    "hypothesis" => VerificationTarget::Hypothesis(target_id),
                    other => return Err(format!("unknown verification target_type: {other}")),
                };
                snap.verifications.insert(
                    id.clone(),
                    Verification {
                        id,
                        target,
                        method,
                        evidence,
                        tier: parse_word(&tier)?,
                        outcome: parse_word(&outcome)?,
                        reason,
                        created_at,
                    },
                );
            }
        }

        Ok(snap)
    }

    pub fn events_since(&self, since: Option<&str>) -> Result<Vec<EventRecord>, String> {
        let min_seq: i64 = match since {
            Some(cursor) => self
                .0
                .query_row("SELECT seq FROM events WHERE id = ?1", [cursor], |r| {
                    r.get(0)
                })
                .optional()
                .map_err(sql)?
                .ok_or_else(|| format!("unknown event cursor {cursor}"))?,
            None => 0,
        };
        let mut stmt = self
            .0
            .prepare(
                "SELECT seq, id, issue_id, actor, kind, payload, created_at
                 FROM events WHERE seq > ?1 ORDER BY seq ASC",
            )
            .map_err(sql)?;
        let rows = stmt
            .query_map([min_seq], |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, Option<String>>(2)?,
                    r.get::<_, String>(3)?,
                    r.get::<_, String>(4)?,
                    r.get::<_, String>(5)?,
                    r.get::<_, String>(6)?,
                ))
            })
            .map_err(sql)?;
        rows.map(|row| {
            let (seq, id, issue_id, actor, kind, payload, created_at) = row.map_err(sql)?;
            let actor: Actor = parse_word(&actor)?;
            let payload: Value =
                serde_json::from_str(&payload).map_err(|e| format!("event {id}: {e}"))?;
            Ok(EventRecord {
                seq,
                id,
                issue_id,
                actor,
                kind,
                payload,
                created_at,
            })
        })
        .collect()
    }

    pub fn latest_event(&self) -> Result<Option<EventRecord>, String> {
        let mut stmt = self
            .0
            .prepare(
                "SELECT seq, id, issue_id, actor, kind, payload, created_at
                 FROM events ORDER BY seq DESC LIMIT 1",
            )
            .map_err(sql)?;
        let row = stmt
            .query_row([], |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, Option<String>>(2)?,
                    r.get::<_, String>(3)?,
                    r.get::<_, String>(4)?,
                    r.get::<_, String>(5)?,
                    r.get::<_, String>(6)?,
                ))
            })
            .optional()
            .map_err(sql)?;
        match row {
            Some((seq, id, issue_id, actor, kind, payload, created_at)) => Ok(Some(EventRecord {
                seq,
                id: id.clone(),
                issue_id,
                actor: parse_word(&actor)?,
                kind,
                payload: serde_json::from_str(&payload).map_err(|e| format!("event {id}: {e}"))?,
                created_at,
            })),
            None => Ok(None),
        }
    }

    pub fn record_plugin_dispatch(
        &mut self,
        scope: &str,
        dispatch_key: &str,
    ) -> Result<bool, String> {
        let now = now_iso();
        let inserted = self
            .0
            .execute(
                "INSERT OR IGNORE INTO plugin_dispatches (scope, dispatch_key, dispatched_at)
                 VALUES (?1, ?2, ?3)",
                params![scope, dispatch_key, now],
            )
            .map_err(sql)?;
        Ok(inserted > 0)
    }

    pub fn create_issue(
        &mut self,
        actor: Actor,
        requested_by: Requester,
        title: String,
        checks: Vec<CheckInput>,
        patch: IssuePatch,
    ) -> Result<String, String> {
        if patch.parent_id.is_none() && checks.is_empty() {
            return Err("an issue without a parent needs at least one acceptance check".into());
        }
        let tx = self
            .0
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(sql)?;
        let id = new_id();
        let now = now_iso();

        let inherited_worktree: Option<String> = match &patch.parent_id {
            Some(parent_id) => {
                ensure_issue_exists(&tx, parent_id)?;
                tx.query_row(
                    "SELECT worktree_path FROM issues WHERE id = ?1",
                    [parent_id],
                    |r| r.get(0),
                )
                .map_err(sql)?
            }
            None => None,
        };
        let worktree_path = patch.worktree_path.or(inherited_worktree);

        let (req_type, req_harness, req_model, req_session) = match &requested_by {
            Requester::Human => ("human", None, None, None),
            Requester::Agent(s) => (
                "agent",
                Some(s.harness.as_str()),
                s.model.as_deref(),
                s.session_id.as_deref(),
            ),
        };
        let priority = word(patch.priority.unwrap_or_default());

        tx.execute(
            "INSERT INTO issues (
                id, title, description, requester_type, requester_harness,
                requester_model, requester_session_id, parent_id, priority,
                due_date, worktree_path, repository, branch, pull_request_url,
                workspace_id, created_at, updated_at
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17)",
            params![
                id,
                title,
                patch.description,
                req_type,
                req_harness,
                req_model,
                req_session,
                patch.parent_id,
                priority,
                patch.due_date,
                worktree_path,
                patch.links.repository,
                patch.links.branch,
                patch.links.pull_request,
                patch.links.workspace,
                now,
                now
            ],
        )
        .map_err(sql)?;

        if let Some(blockers) = &patch.blocked_by {
            for blocker in blockers {
                check_blocker_cycle(&tx, &id, blocker)?;
                tx.execute(
                    "INSERT OR IGNORE INTO issue_dependencies (issue_id, blocker_id) VALUES (?1, ?2)",
                    params![id, blocker],
                )
                .map_err(sql)?;
            }
        }

        for (idx, check) in checks.iter().enumerate() {
            let pos = (idx + 1) as i64;
            let check_id = format!("{id}#{pos}");
            tx.execute(
                "INSERT INTO issue_checks (id, issue_id, position, description, gate_type, command)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![
                    check_id,
                    id,
                    pos,
                    check.description,
                    check.gate.gate_type_str(),
                    check.gate.command()
                ],
            )
            .map_err(sql)?;
        }

        record_event(
            &tx,
            Some(&id),
            actor,
            "issue_created",
            json!({ "title": title }),
            &now,
        )?;
        tx.commit().map_err(sql)?;
        Ok(id)
    }

    pub fn edit_issue(
        &mut self,
        actor: Actor,
        issue_id: &str,
        patch: IssuePatch,
    ) -> Result<String, String> {
        let tx = self
            .0
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(sql)?;
        ensure_issue_exists(&tx, issue_id)?;
        if let Some(parent_id) = &patch.parent_id {
            check_parent_cycle(&tx, issue_id, parent_id)?;
        }
        if let Some(blockers) = &patch.blocked_by {
            for blocker in blockers {
                check_blocker_cycle(&tx, issue_id, blocker)?;
            }
        }

        let inherited_worktree: Option<String> = match &patch.parent_id {
            Some(parent_id) => tx
                .query_row(
                    "SELECT worktree_path FROM issues WHERE id = ?1",
                    [parent_id],
                    |r| r.get(0),
                )
                .map_err(sql)?,
            None => None,
        };

        let now = now_iso();
        if let Some(title) = &patch.title {
            tx.execute(
                "UPDATE issues SET title = ?1, updated_at = ?2 WHERE id = ?3",
                params![title, now, issue_id],
            )
            .map_err(sql)?;
        }
        if let Some(description) = &patch.description {
            tx.execute(
                "UPDATE issues SET description = ?1, updated_at = ?2 WHERE id = ?3",
                params![description, now, issue_id],
            )
            .map_err(sql)?;
        }
        if let Some(parent_id) = &patch.parent_id {
            tx.execute(
                "UPDATE issues SET parent_id = ?1, updated_at = ?2 WHERE id = ?3",
                params![parent_id, now, issue_id],
            )
            .map_err(sql)?;
        }
        if let Some(wt) = &patch.worktree_path {
            tx.execute(
                "UPDATE issues SET worktree_path = ?1, updated_at = ?2 WHERE id = ?3",
                params![wt, now, issue_id],
            )
            .map_err(sql)?;
        } else if let Some(inherited) = &inherited_worktree {
            tx.execute(
                "UPDATE issues SET worktree_path = COALESCE(worktree_path, ?1), updated_at = ?2 WHERE id = ?3",
                params![inherited, now, issue_id],
            )
            .map_err(sql)?;
        }
        if let Some(priority) = patch.priority {
            tx.execute(
                "UPDATE issues SET priority = ?1, updated_at = ?2 WHERE id = ?3",
                params![word(priority), now, issue_id],
            )
            .map_err(sql)?;
        }
        if let Some(due_date) = &patch.due_date {
            tx.execute(
                "UPDATE issues SET due_date = ?1, updated_at = ?2 WHERE id = ?3",
                params![due_date, now, issue_id],
            )
            .map_err(sql)?;
        }
        if let Some(repo) = &patch.links.repository {
            tx.execute(
                "UPDATE issues SET repository = ?1, updated_at = ?2 WHERE id = ?3",
                params![repo, now, issue_id],
            )
            .map_err(sql)?;
        }
        if let Some(branch) = &patch.links.branch {
            tx.execute(
                "UPDATE issues SET branch = ?1, updated_at = ?2 WHERE id = ?3",
                params![branch, now, issue_id],
            )
            .map_err(sql)?;
        }
        if let Some(pr) = &patch.links.pull_request {
            tx.execute(
                "UPDATE issues SET pull_request_url = ?1, updated_at = ?2 WHERE id = ?3",
                params![pr, now, issue_id],
            )
            .map_err(sql)?;
        }
        if let Some(ws) = &patch.links.workspace {
            tx.execute(
                "UPDATE issues SET workspace_id = ?1, updated_at = ?2 WHERE id = ?3",
                params![ws, now, issue_id],
            )
            .map_err(sql)?;
        }
        if let Some(blockers) = &patch.blocked_by {
            tx.execute(
                "DELETE FROM issue_dependencies WHERE issue_id = ?1",
                [issue_id],
            )
            .map_err(sql)?;
            for blocker in blockers {
                tx.execute(
                    "INSERT OR IGNORE INTO issue_dependencies (issue_id, blocker_id) VALUES (?1, ?2)",
                    params![issue_id, blocker],
                )
                .map_err(sql)?;
            }
        }

        let event_id = record_event(
            &tx,
            Some(issue_id),
            actor,
            "issue_edited",
            serde_json::to_value(&patch).unwrap_or(Value::Null),
            &now,
        )?;
        tx.commit().map_err(sql)?;
        Ok(event_id)
    }

    pub fn start_issue(&mut self, actor: Actor, issue_id: &str) -> Result<Option<String>, String> {
        let tx = self
            .0
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(sql)?;
        let (started, closed): (i64, i64) = tx
            .query_row(
                "SELECT started, closed FROM issues WHERE id = ?1",
                [issue_id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()
            .map_err(sql)?
            .ok_or_else(|| format!("unknown issue {issue_id}"))?;
        if started != 0 && closed == 0 {
            return Ok(None);
        }
        let now = now_iso();
        tx.execute(
            "UPDATE issues SET started = 1, closed = 0, deferred = 0, updated_at = ?1 WHERE id = ?2",
            params![now, issue_id],
        )
        .map_err(sql)?;
        let event_id = record_event(&tx, Some(issue_id), actor, "issue_started", json!({}), &now)?;
        tx.commit().map_err(sql)?;
        Ok(Some(event_id))
    }

    pub fn close_issue(&mut self, actor: Actor, issue_id: &str) -> Result<Option<String>, String> {
        let tx = self
            .0
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(sql)?;
        let closed: i64 = tx
            .query_row("SELECT closed FROM issues WHERE id = ?1", [issue_id], |r| {
                r.get(0)
            })
            .optional()
            .map_err(sql)?
            .ok_or_else(|| format!("unknown issue {issue_id}"))?;
        if closed != 0 {
            return Ok(None);
        }
        let now = now_iso();
        tx.execute(
            "UPDATE issues SET closed = 1, deferred = 0, updated_at = ?1 WHERE id = ?2",
            params![now, issue_id],
        )
        .map_err(sql)?;
        let event_id = record_event(&tx, Some(issue_id), actor, "issue_closed", json!({}), &now)?;
        tx.commit().map_err(sql)?;
        Ok(Some(event_id))
    }

    pub fn defer_issue(&mut self, actor: Actor, issue_id: &str) -> Result<Option<String>, String> {
        let tx = self
            .0
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(sql)?;
        let deferred: i64 = tx
            .query_row(
                "SELECT deferred FROM issues WHERE id = ?1",
                [issue_id],
                |r| r.get(0),
            )
            .optional()
            .map_err(sql)?
            .ok_or_else(|| format!("unknown issue {issue_id}"))?;
        if deferred != 0 {
            return Ok(None);
        }
        let now = now_iso();
        tx.execute(
            "UPDATE issues SET deferred = 1, updated_at = ?1 WHERE id = ?2",
            params![now, issue_id],
        )
        .map_err(sql)?;
        let event_id = record_event(&tx, Some(issue_id), actor, "issue_deferred", json!({}), &now)?;
        tx.commit().map_err(sql)?;
        Ok(Some(event_id))
    }

    pub fn resume_issue(&mut self, actor: Actor, issue_id: &str) -> Result<Option<String>, String> {
        let tx = self
            .0
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(sql)?;
        let deferred: i64 = tx
            .query_row(
                "SELECT deferred FROM issues WHERE id = ?1",
                [issue_id],
                |r| r.get(0),
            )
            .optional()
            .map_err(sql)?
            .ok_or_else(|| format!("unknown issue {issue_id}"))?;
        if deferred == 0 {
            return Ok(None);
        }
        let now = now_iso();
        tx.execute(
            "UPDATE issues SET deferred = 0, updated_at = ?1 WHERE id = ?2",
            params![now, issue_id],
        )
        .map_err(sql)?;
        let event_id = record_event(&tx, Some(issue_id), actor, "issue_resumed", json!({}), &now)?;
        tx.commit().map_err(sql)?;
        Ok(Some(event_id))
    }

    pub fn approve_issue(
        &mut self,
        actor: Actor,
        issue_id: &str,
        note: Option<String>,
    ) -> Result<String, String> {
        let tx = self
            .0
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(sql)?;
        ensure_issue_exists(&tx, issue_id)?;
        let now = now_iso();

        let human_count: i64 = tx
            .query_row(
                "SELECT COUNT(*) FROM issue_checks WHERE issue_id = ?1 AND gate_type = 'human'",
                [issue_id],
                |r| r.get(0),
            )
            .map_err(sql)?;
        if human_count > 0 {
            tx.execute(
                "UPDATE issue_checks SET outcome = 'passed'
                 WHERE issue_id = ?1 AND gate_type = 'human' AND (outcome IS NULL OR outcome != 'passed')",
                [issue_id],
            )
            .map_err(sql)?;
        } else {
            tx.execute(
                "UPDATE issue_checks SET outcome = 'passed'
                 WHERE issue_id = ?1 AND gate_type != 'command' AND (outcome IS NULL OR outcome != 'passed')",
                [issue_id],
            )
            .map_err(sql)?;
        }

        let answer = note.clone().unwrap_or_else(|| "approved".into());
        tx.execute(
            "UPDATE issue_questions SET answer = ?1, answered_at = ?2
             WHERE issue_id = ?3 AND answer IS NULL",
            params![answer, now, issue_id],
        )
        .map_err(sql)?;
        tx.execute(
            "UPDATE issues SET deferred = 0, updated_at = ?1 WHERE id = ?2",
            params![now, issue_id],
        )
        .map_err(sql)?;

        let event_id = record_event(
            &tx,
            Some(issue_id),
            actor,
            "issue_approved",
            json!({ "note": note }),
            &now,
        )?;
        tx.commit().map_err(sql)?;
        Ok(event_id)
    }

    pub fn attach_session(
        &mut self,
        actor: Actor,
        issue_id: &str,
        session: Session,
    ) -> Result<Option<String>, String> {
        let tx = self
            .0
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(sql)?;
        ensure_issue_exists(&tx, issue_id)?;
        let now = now_iso();
        let inserted = tx
            .execute(
                "INSERT OR IGNORE INTO issue_sessions (issue_id, harness, model, session_id, attached_at)
                 VALUES (?1, ?2, ?3, ?4, ?5)",
                params![
                    issue_id,
                    session.harness,
                    session.model.as_deref().unwrap_or(""),
                    session.session_id.as_deref().unwrap_or(""),
                    now
                ],
            )
            .map_err(sql)?;
        if inserted == 0 {
            return Ok(None);
        }
        tx.execute(
            "UPDATE issues SET updated_at = ?1 WHERE id = ?2",
            params![now, issue_id],
        )
        .map_err(sql)?;
        let event_id = record_event(
            &tx,
            Some(issue_id),
            actor,
            "session_attached",
            serde_json::to_value(&session).unwrap_or(Value::Null),
            &now,
        )?;
        tx.commit().map_err(sql)?;
        Ok(Some(event_id))
    }

    pub fn ask_question(
        &mut self,
        actor: Actor,
        issue_id: &str,
        prompt: String,
    ) -> Result<String, String> {
        if prompt.trim().is_empty() {
            return Err("question prompt must not be empty".into());
        }
        let tx = self
            .0
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(sql)?;
        ensure_issue_exists(&tx, issue_id)?;
        let id = new_id();
        let now = now_iso();
        tx.execute(
            "INSERT INTO issue_questions (id, issue_id, prompt, asked_at) VALUES (?1, ?2, ?3, ?4)",
            params![id, issue_id, prompt, now],
        )
        .map_err(sql)?;
        record_event(
            &tx,
            Some(issue_id),
            actor,
            "question_asked",
            json!({ "question_id": id, "prompt": prompt }),
            &now,
        )?;
        tx.commit().map_err(sql)?;
        Ok(id)
    }

    pub fn answer_question(
        &mut self,
        actor: Actor,
        question_id: &str,
        answer: String,
    ) -> Result<String, String> {
        let tx = self
            .0
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(sql)?;
        let found: Option<(String, Option<String>)> = tx
            .query_row(
                "SELECT issue_id, answer FROM issue_questions WHERE id = ?1",
                [question_id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()
            .map_err(sql)?;
        let (issue_id, existing) = found.ok_or_else(|| format!("no open question {question_id}"))?;
        if existing.is_some() {
            return Err(format!("no open question {question_id}"));
        }
        let now = now_iso();
        tx.execute(
            "UPDATE issue_questions SET answer = ?1, answered_at = ?2 WHERE id = ?3",
            params![answer, now, question_id],
        )
        .map_err(sql)?;
        let event_id = record_event(
            &tx,
            Some(&issue_id),
            actor,
            "question_answered",
            json!({ "question_id": question_id, "answer": answer }),
            &now,
        )?;
        tx.commit().map_err(sql)?;
        Ok(event_id)
    }

    pub fn add_hypothesis(
        &mut self,
        actor: Actor,
        attempt_id: &str,
        statement: String,
    ) -> Result<String, String> {
        let tx = self
            .0
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(sql)?;
        let issue_id: String = tx
            .query_row(
                "SELECT issue_id FROM issue_attempts WHERE id = ?1",
                [attempt_id],
                |r| r.get(0),
            )
            .optional()
            .map_err(sql)?
            .ok_or_else(|| format!("unknown attempt {attempt_id}"))?;
        let id = new_id();
        let now = now_iso();
        tx.execute(
            "INSERT INTO issue_hypotheses (id, issue_id, attempt_id, statement, status, created_at)
             VALUES (?1, ?2, ?3, ?4, 'open', ?5)",
            params![id, issue_id, attempt_id, statement, now],
        )
        .map_err(sql)?;
        record_event(
            &tx,
            Some(&issue_id),
            actor,
            "hypothesis_added",
            json!({ "hypothesis_id": id, "attempt_id": attempt_id, "statement": statement }),
            &now,
        )?;
        tx.commit().map_err(sql)?;
        Ok(id)
    }

    pub fn update_hypothesis(
        &mut self,
        actor: Actor,
        hypothesis_id: &str,
        status: HypothesisStatus,
    ) -> Result<String, String> {
        let tx = self
            .0
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(sql)?;
        let issue_id: String = tx
            .query_row(
                "SELECT issue_id FROM issue_hypotheses WHERE id = ?1",
                [hypothesis_id],
                |r| r.get(0),
            )
            .optional()
            .map_err(sql)?
            .ok_or_else(|| format!("unknown hypothesis {hypothesis_id}"))?;
        let now = now_iso();
        tx.execute(
            "UPDATE issue_hypotheses SET status = ?1 WHERE id = ?2",
            params![word(status), hypothesis_id],
        )
        .map_err(sql)?;
        let event_id = record_event(
            &tx,
            Some(&issue_id),
            actor,
            "hypothesis_updated",
            json!({ "hypothesis_id": hypothesis_id, "status": status }),
            &now,
        )?;
        tx.commit().map_err(sql)?;
        Ok(event_id)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn record_verification(
        &mut self,
        actor: Actor,
        target: VerificationTarget,
        method: String,
        evidence: String,
        tier: EvidenceTier,
        outcome: CheckOutcome,
        reason: Option<String>,
    ) -> Result<String, String> {
        if evidence.is_empty() || evidence.contains(char::is_whitespace) {
            return Err(
                "evidence must be a pointer (commit, pull request, file:line, or path), not prose"
                    .into(),
            );
        }
        if (outcome == CheckOutcome::Inconclusive) != reason.is_some() {
            return Err("a reason is required for inconclusive outcomes and only for them".into());
        }
        let tx = self
            .0
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(sql)?;
        let (target_type, target_id, issue_id) = match &target {
            VerificationTarget::Check(check_id) => {
                let issue_id: String = tx
                    .query_row(
                        "SELECT issue_id FROM issue_checks WHERE id = ?1",
                        [check_id],
                        |r| r.get(0),
                    )
                    .optional()
                    .map_err(sql)?
                    .ok_or_else(|| format!("unknown check {check_id}"))?;
                tx.execute(
                    "UPDATE issue_checks SET outcome = ?1 WHERE id = ?2",
                    params![word(outcome), check_id],
                )
                .map_err(sql)?;
                ("check", check_id.clone(), issue_id)
            }
            VerificationTarget::Hypothesis(hyp_id) => {
                let issue_id: String = tx
                    .query_row(
                        "SELECT issue_id FROM issue_hypotheses WHERE id = ?1",
                        [hyp_id],
                        |r| r.get(0),
                    )
                    .optional()
                    .map_err(sql)?
                    .ok_or_else(|| format!("unknown hypothesis {hyp_id}"))?;
                ("hypothesis", hyp_id.clone(), issue_id)
            }
        };
        let id = new_id();
        let now = now_iso();
        tx.execute(
            "INSERT INTO verifications (id, target_type, target_id, method, evidence, tier, outcome, reason, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            params![
                id,
                target_type,
                target_id,
                method,
                evidence,
                word(tier),
                word(outcome),
                reason,
                now
            ],
        )
        .map_err(sql)?;
        record_event(
            &tx,
            Some(&issue_id),
            actor,
            "verification_recorded",
            json!({
                "verification_id": id,
                "target": target,
                "outcome": outcome,
                "tier": tier
            }),
            &now,
        )?;
        tx.commit().map_err(sql)?;
        Ok(id)
    }

    pub fn observe_runner(
        &mut self,
        issue_id: &str,
        slot_id: &str,
        agent: Option<String>,
        status: RunnerStatus,
    ) -> Result<Option<String>, String> {
        let tx = self
            .0
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(sql)?;
        ensure_issue_exists(&tx, issue_id)?;
        let current: Option<String> = tx
            .query_row(
                "SELECT status FROM issue_runners WHERE issue_id = ?1 AND slot_id = ?2",
                params![issue_id, slot_id],
                |r| r.get(0),
            )
            .optional()
            .map_err(sql)?;
        let next_word = word(status);
        if current.as_deref() == Some(next_word.as_str()) {
            return Ok(None);
        }
        let now = now_iso();
        tx.execute(
            "INSERT INTO issue_runners (issue_id, slot_id, status, updated_at)
             VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT(issue_id, slot_id) DO UPDATE SET status = excluded.status, updated_at = excluded.updated_at",
            params![issue_id, slot_id, next_word, now],
        )
        .map_err(sql)?;

        let open_attempt: Option<String> = tx
            .query_row(
                "SELECT id FROM issue_attempts WHERE issue_id = ?1 AND slot_id = ?2 AND ended_at IS NULL LIMIT 1",
                params![issue_id, slot_id],
                |r| r.get(0),
            )
            .optional()
            .map_err(sql)?;
        let busy = matches!(status, RunnerStatus::Working | RunnerStatus::Blocked);
        match open_attempt {
            Some(attempt_id) if !busy => {
                tx.execute(
                    "UPDATE issue_attempts SET ended_at = ?1, outcome = ?2 WHERE id = ?3",
                    params![now, next_word, attempt_id],
                )
                .map_err(sql)?;
            }
            None if busy => {
                let prior_attempts: i64 = tx
                    .query_row(
                        "SELECT COUNT(*) FROM issue_attempts WHERE issue_id = ?1",
                        [issue_id],
                        |r| r.get(0),
                    )
                    .map_err(sql)?;
                let has_failed_check: i64 = tx
                    .query_row(
                        "SELECT COUNT(*) FROM issue_checks WHERE issue_id = ?1 AND outcome = 'failed'",
                        [issue_id],
                        |r| r.get(0),
                    )
                    .map_err(sql)?;
                let trigger = if prior_attempts == 0 {
                    AttemptTrigger::Initial
                } else if has_failed_check > 0 {
                    AttemptTrigger::Rework
                } else {
                    AttemptTrigger::FollowUp
                };
                let attempt_id = new_id();
                tx.execute(
                    "INSERT INTO issue_attempts (id, issue_id, slot_id, agent, trigger, started_at)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                    params![attempt_id, issue_id, slot_id, agent, word(trigger), now],
                )
                .map_err(sql)?;
                tx.execute(
                    "UPDATE issues SET deferred = 0, updated_at = ?1 WHERE id = ?2",
                    params![now, issue_id],
                )
                .map_err(sql)?;
            }
            _ => {}
        }

        let event_id = record_event(
            &tx,
            Some(issue_id),
            Actor::Observer,
            "runner_observed",
            json!({ "slot_id": slot_id, "status": status }),
            &now,
        )?;
        tx.commit().map_err(sql)?;
        Ok(Some(event_id))
    }

    pub fn observe_pull_request(
        &mut self,
        issue_id: &str,
        status: PullRequestStatus,
    ) -> Result<Option<String>, String> {
        let tx = self
            .0
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(sql)?;
        let current: Option<Option<String>> = tx
            .query_row(
                "SELECT pull_request_status FROM issues WHERE id = ?1",
                [issue_id],
                |r| r.get(0),
            )
            .optional()
            .map_err(sql)?;
        let current = current.ok_or_else(|| format!("unknown issue {issue_id}"))?;
        let next_word = word(status);
        if current.as_deref() == Some(next_word.as_str()) {
            return Ok(None);
        }
        let now = now_iso();
        tx.execute(
            "UPDATE issues SET pull_request_status = ?1, updated_at = ?2 WHERE id = ?3",
            params![next_word, now, issue_id],
        )
        .map_err(sql)?;
        let event_id = record_event(
            &tx,
            Some(issue_id),
            Actor::Observer,
            "pull_request_observed",
            json!({ "status": status }),
            &now,
        )?;
        tx.commit().map_err(sql)?;
        Ok(Some(event_id))
    }

    pub fn observe_worktree(
        &mut self,
        issue_id: &str,
        present: bool,
    ) -> Result<Option<String>, String> {
        let tx = self
            .0
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(sql)?;
        let current: Option<Option<i64>> = tx
            .query_row(
                "SELECT worktree_present FROM issues WHERE id = ?1",
                [issue_id],
                |r| r.get(0),
            )
            .optional()
            .map_err(sql)?;
        let current = current.ok_or_else(|| format!("unknown issue {issue_id}"))?;
        let next_val = i64::from(present);
        if current == Some(next_val) {
            return Ok(None);
        }
        let now = now_iso();
        tx.execute(
            "UPDATE issues SET worktree_present = ?1, updated_at = ?2 WHERE id = ?3",
            params![next_val, now, issue_id],
        )
        .map_err(sql)?;
        let event_id = record_event(
            &tx,
            Some(issue_id),
            Actor::Observer,
            "worktree_observed",
            json!({ "present": present }),
            &now,
        )?;
        tx.commit().map_err(sql)?;
        Ok(Some(event_id))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_store(prefix: &str) -> (PathBuf, Store) {
        let dir = env::temp_dir().join(format!("{prefix}-{}", ulid::Ulid::new()));
        let store = Store::open(&dir.join("daglite.db")).unwrap();
        (dir, store)
    }

    fn check(description: &str, gate: CheckGate) -> CheckInput {
        CheckInput {
            description: description.into(),
            gate,
        }
    }

    #[test]
    fn crud_is_idempotent_validates_foreign_keys_and_cycles() {
        let (dir, mut store) = temp_store("daglite-store");
        let root = store
            .create_issue(
                Actor::Human,
                Requester::Human,
                "Root issue".into(),
                vec![check("tests pass", CheckGate::Command { command: "true".into() })],
                IssuePatch::default(),
            )
            .unwrap();

        assert!(store.observe_worktree(&root, true).unwrap().is_some());
        assert!(store.observe_worktree(&root, true).unwrap().is_none());
        assert!(store.observe_worktree("nope", true).is_err());

        let child = store
            .create_issue(
                Actor::Human,
                Requester::Human,
                "Child".into(),
                vec![],
                IssuePatch {
                    parent_id: Some(root.clone()),
                    ..IssuePatch::default()
                },
            )
            .unwrap();
        assert!(
            store
                .edit_issue(
                    Actor::Human,
                    &root,
                    IssuePatch {
                        parent_id: Some(child.clone()),
                        ..IssuePatch::default()
                    },
                )
                .is_err()
        );

        let snap = store.snapshot().unwrap();
        assert_eq!(snap.issues.len(), 2);
        assert_eq!(snap.issues[&root].checks.len(), 1);
        assert_eq!(snap.issues[&root].worktree_present, Some(true));
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn defer_resume_and_new_attempt_clear_deferred_state() {
        let (dir, mut store) = temp_store("daglite-defer");
        let issue = store
            .create_issue(
                Actor::Human,
                Requester::Human,
                "Needs review".into(),
                vec![check("Human reviews", CheckGate::Human)],
                IssuePatch::default(),
            )
            .unwrap();
        assert_eq!(
            store.snapshot().unwrap().status_of(&issue),
            IssueStatus::NeedsHuman {
                reason: HumanWaitReason::PendingApproval
            }
        );

        assert!(store.defer_issue(Actor::Human, &issue).unwrap().is_some());
        assert!(store.defer_issue(Actor::Human, &issue).unwrap().is_none());
        assert_eq!(
            store.snapshot().unwrap().status_of(&issue),
            IssueStatus::Deferred
        );

        assert!(store.resume_issue(Actor::Human, &issue).unwrap().is_some());
        assert_eq!(
            store.snapshot().unwrap().status_of(&issue),
            IssueStatus::NeedsHuman {
                reason: HumanWaitReason::PendingApproval
            }
        );

        // Defer again, then start a new runner attempt -> deferred clears automatically
        store.defer_issue(Actor::Human, &issue).unwrap();
        store
            .observe_runner(&issue, "w1:p1", Some("claude".into()), RunnerStatus::Working)
            .unwrap();
        let snap = store.snapshot().unwrap();
        assert!(!snap.issues[&issue].deferred);
        assert_eq!(snap.status_of(&issue), IssueStatus::InProgress);
        assert_eq!(snap.attempts.len(), 1);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn plugin_dispatches_are_deduplicated_independently_of_domain_events() {
        let (dir, mut store) = temp_store("daglite-dispatch");
        assert!(store.record_plugin_dispatch("reminder", "att-1").unwrap());
        assert!(!store.record_plugin_dispatch("reminder", "att-1").unwrap());
        assert!(store.record_plugin_dispatch("coordinator", "att-1").unwrap());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn concurrent_first_opens_all_succeed() {
        for _ in 0..50 {
            let dir = env::temp_dir().join(format!("daglite-race-{}", ulid::Ulid::new()));
            let path = dir.join("daglite.db");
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
