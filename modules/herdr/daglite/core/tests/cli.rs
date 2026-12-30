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
fn an_issue_is_requested_by_the_human_and_completes_on_verified_criteria_without_any_ingest_source()
{
    let state = std::env::temp_dir().join(format!("daglite-core-cli-{}", ulid::Ulid::new()));
    let issue = daglite(
        &state,
        &[
            "issue",
            "add",
            "--title",
            "Write the report",
            "--criterion",
            "report exists",
        ],
    );
    let issue = issue.trim();
    daglite(
        &state,
        &[
            "verify",
            "--criterion",
            &format!("{issue}#1"),
            "--method",
            "ls report.md",
            "--evidence",
            "report.md",
            "--tier",
            "verified",
            "--verdict",
            "verified",
        ],
    );
    let folded: Value = serde_json::from_str(&daglite(&state, &["state"])).unwrap();
    assert_eq!(folded["issues"][issue]["requested_by"], "human");
    let listed = daglite(&state, &["query", "state:done"]);
    assert!(listed.contains("Write the report"), "{listed}");
    std::fs::remove_dir_all(&state).unwrap();
}

#[test]
fn plan_approval_unblocks_ready_issues_and_verify_run_sessions_and_events_work() {
    let state = std::env::temp_dir().join(format!("daglite-core-flow-{}", ulid::Ulid::new()));
    // 1. Plan node with manual criterion + open ask
    let plan = daglite(
        &state,
        &[
            "issue",
            "add",
            "--title",
            "Plan auth refactor",
            "--criterion",
            "Human approves DAG plan",
        ],
    );
    let plan = plan.trim();
    daglite(&state, &["ask", "open", "--issue", plan, "OK to proceed?"]);

    // 2. Two child implementation tasks blocked by plan, with priorities p2 and p0
    let low = daglite(
        &state,
        &[
            "issue",
            "add",
            "--title",
            "Update docs",
            "--criterion",
            "docs pass",
            "--check",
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
            "--criterion",
            "unit tests pass",
            "--check",
            "1=true",
            "--blocked-by",
            plan,
            "--priority",
            "p0",
        ],
    );
    let high = high.trim();

    // Before approval, nothing is ready
    assert!(daglite(&state, &["ready"]).trim().is_empty());

    // 3. Human approves plan -> plan becomes done, high & low become ready in priority order
    let approve_event = daglite(&state, &["approve", plan, "--note", "looks good"]);
    let approve_event = approve_event.trim();
    let ready: Value = serde_json::from_str(&daglite(&state, &["ready", "--json"])).unwrap();
    let ready_ids: Vec<&str> = ready
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v["id"].as_str().unwrap())
        .collect();
    assert_eq!(ready_ids, vec![high, low]);

    // 4. Attach harness-agnostic sessions (deduplicated)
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
            "--session",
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
            "--session",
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
            "--session",
            "sess-2",
        ],
    );

    // 5. Declarative verify --run passes and marks high as done
    daglite(&state, &["verify", "--criterion", &format!("{high}#1"), "--run"]);
    let folded: Value = serde_json::from_str(&daglite(&state, &["state"])).unwrap();
    assert_eq!(folded["issues"][high]["sessions"].as_array().unwrap().len(), 2);
    let done_list = daglite(&state, &["query", "state:done"]);
    assert!(done_list.contains("Implement handler"), "{done_list}");

    // 6. Pull events strictly after approve_event
    let pulled: Value = serde_json::from_str(&daglite(
        &state,
        &["events", "--since", approve_event, "--json"],
    ))
    .unwrap();
    let kinds: Vec<&str> = pulled
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["body"]["kind"].as_str().unwrap())
        .collect();
    assert_eq!(
        kinds,
        vec!["session_attached", "session_attached", "verification_recorded"]
    );

    std::fs::remove_dir_all(&state).unwrap();
}

#[test]
fn explicit_human_criterion_promotes_to_waiting_human_without_ask_open() {
    let state = std::env::temp_dir().join(format!("daglite-human-gate-{}", ulid::Ulid::new()));
    // Plan node with only --human-criterion immediately enters waiting_human
    let plan = daglite(
        &state,
        &[
            "issue",
            "add",
            "--title",
            "Approve DAG plan",
            "--human-criterion",
            "Human reviews DAG",
        ],
    );
    let plan = plan.trim();
    let waiting = daglite(&state, &["query", "@human"]);
    assert!(waiting.contains("Approve DAG plan"), "{waiting}");

    // Mixed node: command criterion + human criterion
    let mixed = daglite(
        &state,
        &[
            "issue",
            "add",
            "--title",
            "Implement mobile UI",
            "--criterion",
            "unit tests pass",
            "--check",
            "1=true",
            "--human-criterion",
            "Visual check on iPhone",
        ],
    );
    let mixed = mixed.trim();
    // Before command criterion passes, mixed is NOT waiting_human
    assert!(!daglite(&state, &["query", "@human"]).contains("Implement mobile UI"));

    // Once command criterion passes via --run, mixed automatically enters waiting_human
    daglite(&state, &["verify", "--criterion", &format!("{mixed}#1"), "--run"]);
    assert!(daglite(&state, &["query", "@human"]).contains("Implement mobile UI"));

    // Approving mixed completes it
    daglite(&state, &["approve", mixed]);
    assert!(daglite(&state, &["query", "state:done"]).contains("Implement mobile UI"));
    std::fs::remove_dir_all(&state).unwrap();
}
