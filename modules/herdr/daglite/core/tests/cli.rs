use std::path::PathBuf;
use std::process::Command;

use serde_json::Value;

fn daglite(state: &PathBuf, args: &[&str]) -> String {
    let output = Command::new(env!("CARGO_BIN_EXE_daglite"))
        .args(args)
        .env("XDG_STATE_HOME", state)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap()
}

#[test]
fn issue_completes_on_passed_checks_without_any_observer_source() {
    let state = std::env::temp_dir().join(format!("daglite-core-cli-{}", ulid::Ulid::new()));
    let issue = daglite(
        &state,
        &[
            "issue",
            "add",
            "--title",
            "Write the report",
            "--check",
            "report exists",
        ],
    );
    let issue = issue.trim();
    daglite(
        &state,
        &[
            "check",
            "pass",
            &format!("{issue}#1"),
            "--note",
            "report.md",
        ],
    );
    let snap: Value = serde_json::from_str(&daglite(&state, &["snapshot"])).unwrap();
    assert_eq!(snap["issues"][issue]["requested_by"], "human");
    let listed = daglite(&state, &["query", "status:completed"]);
    assert!(listed.contains("Write the report"), "{listed}");
    std::fs::remove_dir_all(&state).unwrap();
}

#[test]
fn plan_approval_unblocks_ready_issues_and_check_run_sessions_and_events_work() {
    let state = std::env::temp_dir().join(format!("daglite-core-flow-{}", ulid::Ulid::new()));
    let plan = daglite(
        &state,
        &[
            "issue",
            "add",
            "--title",
            "Plan auth refactor",
            "--human-check",
            "Human approves DAG plan",
        ],
    );
    let plan = plan.trim();
    daglite(
        &state,
        &["question", "ask", "--issue", plan, "OK to proceed?"],
    );

    let low = daglite(
        &state,
        &[
            "issue",
            "add",
            "--title",
            "Update docs",
            "--check",
            "docs pass",
            "--command",
            "1=true",
            "--blocked-by",
            plan,
            "--priority",
            "p2",
        ],
    );
    let low = low.trim();
    let high = daglite(
        &state,
        &[
            "issue",
            "add",
            "--title",
            "Implement handler",
            "--check",
            "unit tests pass",
            "--command",
            "1=true",
            "--blocked-by",
            plan,
            "--priority",
            "p0",
        ],
    );
    let high = high.trim();

    assert!(daglite(&state, &["ready"]).trim().is_empty());

    let approve_event = daglite(
        &state,
        &["issue", "approve", plan, "--note", "looks good"],
    );
    let approve_event = approve_event.trim();
    let ready: Value = serde_json::from_str(&daglite(&state, &["ready", "--json"])).unwrap();
    let ready_ids: Vec<&str> = ready
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v["id"].as_str().unwrap())
        .collect();
    assert_eq!(ready_ids, vec![high, low]);

    daglite(
        &state,
        &[
            "session",
            "attach",
            "--issue",
            high,
            "--harness",
            "claude",
            "--model",
            "opus",
            "--session-id",
            "sess-1",
        ],
    );
    daglite(
        &state,
        &[
            "session",
            "attach",
            "--issue",
            high,
            "--harness",
            "claude",
            "--model",
            "opus",
            "--session-id",
            "sess-1",
        ],
    );
    daglite(
        &state,
        &[
            "session",
            "attach",
            "--issue",
            high,
            "--harness",
            "codex",
            "--session-id",
            "sess-2",
        ],
    );

    daglite(&state, &["check", "run", &format!("{high}#1")]);
    let snap: Value = serde_json::from_str(&daglite(&state, &["snapshot"])).unwrap();
    assert_eq!(snap["issues"][high]["sessions"].as_array().unwrap().len(), 2);
    let completed = daglite(&state, &["query", "status:completed"]);
    assert!(completed.contains("Implement handler"), "{completed}");

    let pulled: Value = serde_json::from_str(&daglite(
        &state,
        &["events", "--since", approve_event, "--json"],
    ))
    .unwrap();
    let kinds: Vec<&str> = pulled
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["kind"].as_str().unwrap())
        .collect();
    assert_eq!(
        kinds,
        vec!["session_attached", "session_attached", "check_updated"]
    );

    std::fs::remove_dir_all(&state).unwrap();
}

#[test]
fn human_check_promotes_to_needs_human_and_defer_hides_until_resumed() {
    let state = std::env::temp_dir().join(format!("daglite-human-gate-{}", ulid::Ulid::new()));
    let plan = daglite(
        &state,
        &[
            "issue",
            "add",
            "--title",
            "Approve DAG plan",
            "--human-check",
            "Human reviews DAG",
        ],
    );
    let plan = plan.trim();
    assert!(daglite(&state, &["query", "@human"]).contains("Approve DAG plan"));

    daglite(&state, &["issue", "defer", plan]);
    assert!(!daglite(&state, &["query", "@human"]).contains("Approve DAG plan"));
    assert!(daglite(&state, &["query", "status:deferred"]).contains("Approve DAG plan"));

    daglite(&state, &["issue", "resume", plan]);
    assert!(daglite(&state, &["query", "@human"]).contains("Approve DAG plan"));

    let mixed = daglite(
        &state,
        &[
            "issue",
            "add",
            "--title",
            "Implement mobile UI",
            "--check",
            "unit tests pass",
            "--command",
            "1=true",
            "--human-check",
            "Visual check on iPhone",
        ],
    );
    let mixed = mixed.trim();
    assert!(!daglite(&state, &["query", "@human"]).contains("Implement mobile UI"));

    daglite(&state, &["check", "run", &format!("{mixed}#1")]);
    assert!(daglite(&state, &["query", "@human"]).contains("Implement mobile UI"));

    daglite(&state, &["issue", "approve", mixed]);
    assert!(daglite(&state, &["query", "status:completed"]).contains("Implement mobile UI"));
    std::fs::remove_dir_all(&state).unwrap();
}
