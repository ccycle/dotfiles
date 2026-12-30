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
