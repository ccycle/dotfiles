use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::process::{Command, Output};

use serde_json::Value;

const STUB_HERDR: &str = r#"#!/bin/sh
case "$1 $2" in
"workspace list") echo '{"result":{"workspaces":[{"workspace_id":"w1","worktree":{"repo_key":"/r/.git","repo_root":"@ROOT@","checkout_path":"/w/feat"}},{"workspace_id":"w2","worktree":{"repo_key":"/r/.git","repo_root":"@ROOT@","checkout_path":"/w/loose"}}]}}' ;;
"worktree list") echo '{"result":{"worktrees":[{"path":"/w/feat","branch":"feat"},{"path":"/w/loose","branch":"loose"}]}}' ;;
"agent list") echo '{"result":{"agents":[{"pane_id":"w1:p1","workspace_id":"w1","agent":"claude","agent_status":"blocked"}]}}' ;;
"agent prompt") printf "%s %s\n" "$3" "$4" >> "@ROOT@/prompts" ;;
*) exit 1 ;;
esac
"#;

const STUB_GH: &str = r#"#!/bin/sh
case "$2" in
list) echo '[{"url":"https://github.com/o/r/pull/1"}]' ;;
*) echo '{"state":"MERGED","isDraft":false}' ;;
esac
"#;

const STUB_GIT: &str = r#"#!/bin/sh
case "$*" in
remote) echo origin ;;
"remote get-url origin") echo https://github.com/o/r.git ;;
*) exit 1 ;;
esac
"#;

struct Sandbox(PathBuf);

impl Sandbox {
    fn new() -> Sandbox {
        let dir = std::env::temp_dir().join(format!("herdr-graphs-it-{}", ulid::Ulid::new()));
        fs::create_dir_all(&dir).unwrap();
        let root = dir.to_str().unwrap();
        for (name, script) in [("herdr", STUB_HERDR), ("gh", STUB_GH), ("git", STUB_GIT)] {
            fs::write(dir.join(name), script.replace("@ROOT@", root)).unwrap();
            fs::set_permissions(dir.join(name), fs::Permissions::from_mode(0o755)).unwrap();
        }
        fs::write(
            dir.join("config.toml"),
            "[forges.\"github.com\"]\ncli = \"gh\"\n",
        )
        .unwrap();
        Sandbox(dir)
    }

    fn run(&self, args: &[&str], event: Option<&str>) -> String {
        let output = self.output(args, event);
        assert!(
            output.status.success(),
            "{args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8(output.stdout).unwrap()
    }

    fn output(&self, args: &[&str], event: Option<&str>) -> Output {
        let mut command = Command::new(env!("CARGO_BIN_EXE_herdr-graphs"));
        command
            .args(args)
            .env("XDG_STATE_HOME", &self.0)
            .env("HERDR_PLUGIN_CONFIG_DIR", &self.0)
            .env("HERDR_BIN_PATH", self.0.join("herdr"))
            .env("PATH", format!("{}:/usr/bin:/bin", self.0.display()));
        if let Some(event) = event {
            command.env("HERDR_PLUGIN_EVENT_JSON", event);
        }
        command.output().unwrap()
    }

    fn task(&self) -> String {
        self.task_with(&["--pr", "https://github.com/o/r/pull/1"])
    }

    fn task_with(&self, extra: &[&str]) -> String {
        let mut args = vec![
            "task",
            "add",
            "--by",
            "agent",
            "--title",
            "t",
            "--done-when",
            "c",
            "--repo",
            "/r/.git",
            "--branch",
            "feat",
            "--workspace",
            "w1",
        ];
        args.extend(extra);
        self.run(&args, None).trim().into()
    }

    fn state(&self) -> Value {
        serde_json::from_str(&self.run(&["state"], None)).unwrap()
    }

    fn blocked(&self) -> Vec<String> {
        let listed: Value =
            serde_json::from_str(&self.run(&["query", "status:blocked", "--json"], None)).unwrap();
        listed
            .as_array()
            .unwrap()
            .iter()
            .filter(|shown| shown["matched"] == true)
            .map(|shown| shown["node"]["id"].as_str().unwrap().to_string())
            .collect()
    }

    fn event_count(&self) -> usize {
        let db = rusqlite::Connection::open(self.0.join("herdr-graphs/events.db")).unwrap();
        db.query_row("SELECT count(*) FROM events", [], |row| row.get(0))
            .unwrap()
    }
}

impl Drop for Sandbox {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn status(workspace: &str, status: &str) -> String {
    format!(
        r#"{{"event":"pane_agent_status_changed","data":{{"type":"pane_agent_status_changed","pane_id":"{workspace}:p1","workspace_id":"{workspace}","agent_status":"{status}","agent":"claude"}}}}"#
    )
}

const REMOVED: &str = r#"{"event":"worktree_removed","data":{"type":"worktree_removed","workspace_id":"w1","workspace":{"workspace_id":"w1","number":2,"label":"feat","focused":true,"pane_count":1,"tab_count":1,"active_tab_id":"w1:t1","agent_status":"unknown","worktree":{"repo_key":"/r/.git","repo_name":"r","repo_root":"@ROOT@","checkout_path":"/w/feat","is_linked_worktree":true}},"worktree":{"path":"/w/feat","branch":"feat","is_bare":false,"is_detached":false,"is_prunable":false,"is_linked_worktree":true,"label":"r"},"forced":true}}"#;

#[test]
fn hook_records_events_of_linked_workspaces_and_ignores_the_rest() {
    let sandbox = Sandbox::new();
    let task = sandbox.task();

    sandbox.run(&["hook"], Some(&status("w2", "blocked")));
    sandbox.run(&["hook"], Some(&status("w7", "blocked")));
    assert_eq!(sandbox.event_count(), 1);

    sandbox.run(&["hook"], Some(&status("w1", "blocked")));
    assert_eq!(sandbox.blocked(), [task.as_str()]);

    sandbox.run(&["hook"], Some(REMOVED));
    let state = sandbox.state();
    assert_eq!(state["tasks"][&task]["worktree_present"], false);
    assert_eq!(state["tasks"][&task]["panes"]["w1:p1"], "unknown");
    assert_eq!(sandbox.blocked(), Vec::<String>::new());
}

#[test]
fn closing_a_pane_unblocks_its_task() {
    let sandbox = Sandbox::new();
    sandbox.task();
    sandbox.run(&["hook"], Some(&status("w1", "blocked")));
    let closed = r#"{"event":"pane_closed","data":{"type":"pane_closed","pane_id":"w1:p1","workspace_id":"w1"}}"#;
    sandbox.run(&["hook"], Some(closed));
    assert_eq!(sandbox.blocked(), Vec::<String>::new());
}

#[test]
fn reconcile_records_only_what_changed() {
    let sandbox = Sandbox::new();
    let task = sandbox.task();

    sandbox.run(&["reconcile"], None);
    let first = sandbox.event_count();
    let state = sandbox.state();
    assert_eq!(state["tasks"][&task]["panes"]["w1:p1"], "blocked");
    assert_eq!(state["tasks"][&task]["worktree_present"], true);
    assert_eq!(state["tasks"][&task]["pr_state"], "merged");
    assert_eq!(first, 4);

    sandbox.run(&["reconcile"], None);
    let focused =
        r#"{"event":"workspace_focused","data":{"type":"workspace_focused","workspace_id":"w1"}}"#;
    sandbox.run(&["hook"], Some(focused));
    assert_eq!(sandbox.event_count(), first);
}

#[test]
fn a_workspace_whose_checkout_cannot_be_listed_does_not_stop_reconcile() {
    let sandbox = Sandbox::new();
    let task = sandbox.task();
    let stub = sandbox.0.join("herdr");
    let script = fs::read_to_string(&stub)
        .unwrap()
        .replace(
            r#""workspaces":["#,
            r#""workspaces":[{"workspace_id":"w0","worktree":{"repo_key":"/r/.git","repo_root":"/r","checkout_path":"/w/dead"}},"#,
        )
        .replace(
            r#""worktree list") "#,
            r#""worktree list") [ "$4" = /w/dead ] && { echo not_git_worktree >&2; exit 1; }; "#,
        );
    fs::write(&stub, script).unwrap();

    let output = sandbox.output(&["reconcile"], None);
    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("workspace w0: "), "{stderr}");
    assert!(stderr.contains("not_git_worktree"), "{stderr}");
    let state = sandbox.state();
    assert_eq!(state["tasks"][&task]["panes"]["w1:p1"], "blocked");
    assert_eq!(state["tasks"][&task]["pr_state"], "merged");
}

#[test]
fn reconcile_links_the_pr_of_the_task_branch() {
    let sandbox = Sandbox::new();
    let task = sandbox.task_with(&[]);

    sandbox.run(&["reconcile"], None);
    let state = sandbox.state();
    assert_eq!(
        state["tasks"][&task]["links"]["pr"],
        "https://github.com/o/r/pull/1"
    );
    assert_eq!(state["tasks"][&task]["pr_state"], "merged");

    let count = sandbox.event_count();
    sandbox.run(&["reconcile"], None);
    assert_eq!(sandbox.event_count(), count);
}

impl Sandbox {
    fn statuses(&self, workspace: &str, statuses: &[&str]) {
        for s in statuses {
            self.run(&["hook"], Some(&status(workspace, s)));
        }
    }

    fn prompts(&self) -> Vec<String> {
        fs::read_to_string(self.0.join("prompts"))
            .map(|p| p.lines().map(Into::into).collect())
            .unwrap_or_default()
    }
}

#[test]
fn a_resting_agent_with_unverified_criteria_is_nudged_once_per_attempt() {
    let sandbox = Sandbox::new();
    let task = sandbox.task();

    sandbox.statuses("w1", &["working", "idle"]);
    let prompts = sandbox.prompts();
    assert_eq!(prompts.len(), 1);
    let criterion = format!("{task}#1");
    assert!(prompts[0].starts_with("w1:p1 "), "{}", prompts[0]);
    assert!(
        prompts[0].contains(&format!("herdr-graphs verify --criterion {criterion} ")),
        "{}",
        prompts[0]
    );
    assert!(
        prompts[0].contains("herdr-graphs ask open"),
        "{}",
        prompts[0]
    );

    sandbox.statuses("w1", &["done", "idle"]);
    assert_eq!(sandbox.prompts().len(), 1);

    sandbox.statuses("w1", &["working", "done"]);
    assert_eq!(sandbox.prompts().len(), 2);
}

#[test]
fn no_nudge_when_verdicts_are_recorded_the_pane_is_blocked_or_no_task_is_registered() {
    let sandbox = Sandbox::new();
    let task = sandbox.task();

    sandbox.statuses("w1", &["working", "blocked"]);
    sandbox.statuses("w2", &["working", "idle"]);
    assert_eq!(sandbox.prompts(), Vec::<String>::new());

    let criterion = format!("{task}#1");
    sandbox.run(
        &[
            "verify",
            "--criterion",
            &criterion,
            "--method",
            "m",
            "--evidence",
            "e",
            "--tier",
            "verified",
            "--verdict",
            "verified",
        ],
        None,
    );
    sandbox.statuses("w1", &["idle"]);
    assert_eq!(sandbox.prompts(), Vec::<String>::new());
}

#[test]
fn removing_a_never_reconciled_worktree_links_its_pr() {
    let sandbox = Sandbox::new();
    let task = sandbox.task_with(&[]);
    let removed = REMOVED.replace("@ROOT@", sandbox.0.to_str().unwrap());

    sandbox.run(&["hook"], Some(&removed));
    let state = sandbox.state();
    assert_eq!(
        state["tasks"][&task]["links"]["pr"],
        "https://github.com/o/r/pull/1"
    );
    assert_eq!(state["tasks"][&task]["pr_state"], "merged");
    assert_eq!(state["tasks"][&task]["worktree_present"], false);
}

#[test]
fn a_failed_pr_lookup_still_records_the_removal() {
    let sandbox = Sandbox::new();
    let task = sandbox.task_with(&[]);

    let output = sandbox.output(&["hook"], Some(REMOVED));
    assert!(!output.status.success());
    assert_eq!(sandbox.state()["tasks"][&task]["worktree_present"], false);
}

#[test]
fn task_titles_are_limited_to_64_characters() {
    let sandbox = Sandbox::new();
    let add = |title: &str| {
        sandbox.output(
            &[
                "task",
                "add",
                "--by",
                "agent",
                "--title",
                title,
                "--done-when",
                "x",
            ],
            None,
        )
    };
    for title in ["a".repeat(64), "\u{3042}".repeat(64)] {
        assert!(add(&title).status.success(), "{title}");
    }
    for title in ["a".repeat(65), "\u{3042}".repeat(65)] {
        let output = add(&title);
        assert!(!output.status.success(), "{title}");
        let error = String::from_utf8_lossy(&output.stderr);
        assert!(
            error.contains("title is 65 characters, the limit is 64"),
            "{error}"
        );
    }
}
