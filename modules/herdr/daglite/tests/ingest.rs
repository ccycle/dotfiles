use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::process::{Command, Output};

use serde_json::Value;

const STUB_HERDR: &str = r#"#!/bin/sh
echo "$1 $2" >> "@ROOT@/herdr-calls"
case "$1 $2" in
"workspace list") echo '{"result":{"workspaces":[{"workspace_id":"w1","worktree":{"repo_key":"/r/.git","repo_root":"@ROOT@","checkout_path":"/w/feat"}},{"workspace_id":"w2","worktree":{"repo_key":"/r/.git","repo_root":"@ROOT@","checkout_path":"/w/loose"}}]}}' ;;
"worktree list") echo '{"result":{"worktrees":[{"path":"/w/feat","branch":"feat"},{"path":"/w/loose","branch":"loose"}]}}' ;;
"agent list") echo '{"result":{"agents":[{"pane_id":"w1:p1","workspace_id":"w1","agent":"claude","agent_status":"blocked","agent_session":{"kind":"id","value":"s-123"}}]}}' ;;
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
        let dir = std::env::temp_dir().join(format!("daglite-it-{}", ulid::Ulid::new()));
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
        self.run_in(None, args, event)
    }

    fn run_in(&self, pane: Option<&str>, args: &[&str], event: Option<&str>) -> String {
        let output = self.output_in(pane, args, event);
        assert!(
            output.status.success(),
            "{args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8(output.stdout).unwrap()
    }

    fn output(&self, args: &[&str], event: Option<&str>) -> Output {
        self.output_in(None, args, event)
    }

    fn output_in(&self, pane: Option<&str>, args: &[&str], event: Option<&str>) -> Output {
        let mut command = Command::new(env!("CARGO_BIN_EXE_daglite"));
        match pane {
            Some(pane) => command.env("HERDR_PANE_ID", pane),
            None => command.env_remove("HERDR_PANE_ID"),
        };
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

    fn issue(&self) -> String {
        self.issue_with(&["--pr", "https://github.com/o/r/pull/1"])
    }

    fn issue_with(&self, extra: &[&str]) -> String {
        let mut args = vec![
            "issue",
            "add",
            "--title",
            "t",
            "--criterion",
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
            serde_json::from_str(&self.run(&["query", "state:waiting_human", "--json"], None))
                .unwrap();
        listed
            .as_array()
            .unwrap()
            .iter()
            .filter(|shown| shown["matched"] == true)
            .map(|shown| shown["node"]["id"].as_str().unwrap().to_string())
            .collect()
    }

    fn event_count(&self) -> usize {
        let db = rusqlite::Connection::open(self.0.join("daglite/issues.db")).unwrap();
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
    let issue = sandbox.issue();

    sandbox.run(&["hook"], Some(&status("w2", "blocked")));
    sandbox.run(&["hook"], Some(&status("w7", "blocked")));
    assert_eq!(sandbox.event_count(), 1);

    sandbox.run(&["hook"], Some(&status("w1", "blocked")));
    assert_eq!(sandbox.blocked(), [issue.as_str()]);

    sandbox.run(&["hook"], Some(REMOVED));
    let state = sandbox.state();
    assert_eq!(state["issues"][&issue]["worktree_present"], false);
    assert_eq!(state["issues"][&issue]["panes"]["w1:p1"], "unknown");
    assert_eq!(sandbox.blocked(), Vec::<String>::new());
}

#[test]
fn closing_a_pane_unblocks_its_issue() {
    let sandbox = Sandbox::new();
    sandbox.issue();
    sandbox.run(&["hook"], Some(&status("w1", "blocked")));
    let closed = r#"{"event":"pane_closed","data":{"type":"pane_closed","pane_id":"w1:p1","workspace_id":"w1"}}"#;
    sandbox.run(&["hook"], Some(closed));
    assert_eq!(sandbox.blocked(), Vec::<String>::new());
}

#[test]
fn reconcile_records_only_what_changed() {
    let sandbox = Sandbox::new();
    let issue = sandbox.issue();

    sandbox.run(&["reconcile"], None);
    let first = sandbox.event_count();
    let state = sandbox.state();
    assert_eq!(state["issues"][&issue]["panes"]["w1:p1"], "blocked");
    assert_eq!(state["issues"][&issue]["worktree_present"], true);
    assert_eq!(state["issues"][&issue]["pr_state"], "merged");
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
    let issue = sandbox.issue();
    let stub = sandbox.0.join("herdr");
    let script = fs::read_to_string(&stub)
        .unwrap()
        .replace(
            r#""workspaces":["#,
            r#""workspaces":[{"workspace_id":"w0","worktree":{"repo_key":"/dead/.git","repo_root":"/dead","checkout_path":"/dead"}},"#,
        )
        .replace(
            r#""worktree list") "#,
            r#""worktree list") [ "$4" = /dead ] && { echo not_git_worktree >&2; exit 1; }; "#,
        );
    fs::write(&stub, script).unwrap();

    let output = sandbox.output(&["reconcile"], None);
    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("workspace w0: "), "{stderr}");
    assert!(stderr.contains("not_git_worktree"), "{stderr}");
    let state = sandbox.state();
    assert_eq!(state["issues"][&issue]["panes"]["w1:p1"], "blocked");
    assert_eq!(state["issues"][&issue]["pr_state"], "merged");
}

#[test]
fn reconcile_lists_the_worktrees_of_a_repository_once() {
    let sandbox = Sandbox::new();
    sandbox.issue();
    let args = [
        "issue",
        "add",
        "--title",
        "u",
        "--criterion",
        "c",
        "--repo",
        "/r/.git",
        "--branch",
        "loose",
        "--workspace",
        "w2",
    ];
    sandbox.run(&args, None);
    sandbox.run(&["reconcile"], None);
    let calls = fs::read_to_string(sandbox.0.join("herdr-calls")).unwrap();
    let listed = calls.lines().filter(|c| *c == "worktree list").count();
    assert_eq!(listed, 1, "{calls}");
}

#[test]
fn reconcile_links_the_pr_of_the_issue_branch() {
    let sandbox = Sandbox::new();
    let issue = sandbox.issue_with(&[]);

    sandbox.run(&["reconcile"], None);
    let state = sandbox.state();
    assert_eq!(
        state["issues"][&issue]["links"]["pr"],
        "https://github.com/o/r/pull/1"
    );
    assert_eq!(state["issues"][&issue]["pr_state"], "merged");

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
    let issue = sandbox.issue();

    sandbox.statuses("w1", &["working", "idle"]);
    let prompts = sandbox.prompts();
    assert_eq!(prompts.len(), 1);
    let criterion = format!("{issue}#1");
    assert!(prompts[0].starts_with("w1:p1 "), "{}", prompts[0]);
    assert!(
        prompts[0].contains(&format!("daglite verify --criterion {criterion} ")),
        "{}",
        prompts[0]
    );
    assert!(
        prompts[0].contains(&format!("daglite ask open --issue {issue} ")),
        "{}",
        prompts[0]
    );

    sandbox.statuses("w1", &["done", "idle"]);
    assert_eq!(sandbox.prompts().len(), 1);

    sandbox.statuses("w1", &["working", "done"]);
    assert_eq!(sandbox.prompts().len(), 2);
}

#[test]
fn no_nudge_when_verdicts_are_recorded_the_pane_is_blocked_or_no_issue_is_registered() {
    let sandbox = Sandbox::new();
    let issue = sandbox.issue();

    sandbox.statuses("w1", &["working", "blocked"]);
    sandbox.statuses("w2", &["working", "idle"]);
    assert_eq!(sandbox.prompts(), Vec::<String>::new());

    let criterion = format!("{issue}#1");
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
    let issue = sandbox.issue_with(&[]);
    let removed = REMOVED.replace("@ROOT@", sandbox.0.to_str().unwrap());

    sandbox.run(&["hook"], Some(&removed));
    let state = sandbox.state();
    assert_eq!(
        state["issues"][&issue]["links"]["pr"],
        "https://github.com/o/r/pull/1"
    );
    assert_eq!(state["issues"][&issue]["pr_state"], "merged");
    assert_eq!(state["issues"][&issue]["worktree_present"], false);
}

#[test]
fn a_failed_pr_lookup_still_records_the_removal() {
    let sandbox = Sandbox::new();
    let issue = sandbox.issue_with(&[]);

    let output = sandbox.output(&["hook"], Some(REMOVED));
    assert!(!output.status.success());
    assert_eq!(sandbox.state()["issues"][&issue]["worktree_present"], false);
}

#[test]
fn titles_and_descriptions_are_limited_in_characters() {
    let sandbox = Sandbox::new();
    let add = |flag: &str, text: &str| {
        let title = if flag == "--title" { text } else { "t" };
        let mut args = vec!["issue", "add", "--title", title, "--criterion", "x"];
        if flag == "--description" {
            args.extend(["--description", text]);
        }
        sandbox.output(&args, None)
    };
    for (flag, limit) in [("--title", 64), ("--description", 1024)] {
        for unit in ["a", "\u{3042}"] {
            assert!(add(flag, &unit.repeat(limit)).status.success(), "{flag}");
            let output = add(flag, &unit.repeat(limit + 1));
            assert!(!output.status.success(), "{flag}");
            let error = String::from_utf8_lossy(&output.stderr);
            let expected = format!("is {} characters, the limit is {limit}", limit + 1);
            assert!(error.contains(&expected), "{error}");
        }
    }
}

#[test]
fn requested_by_is_the_agent_of_herdr_pane_id_and_human_without_it() {
    let sandbox = Sandbox::new();
    let add = ["issue", "add", "--title", "t", "--criterion", "c"];
    let from_agent = sandbox.run_in(Some("w1:p1"), &add, None);
    let from_shell = sandbox.run_in(Some("w2:p9"), &add, None);
    let from_human = sandbox.run(&add, None);
    let state = sandbox.state();
    let requested = |id: &str| state["issues"][id.trim()]["requested_by"].clone();
    assert_eq!(
        requested(&from_agent),
        serde_json::json!({"agent": {"harness": "claude", "model": null, "session": "s-123"}})
    );
    assert_eq!(requested(&from_shell), "human");
    assert_eq!(requested(&from_human), "human");
}

#[test]
fn a_tree_of_sub_issues_shows_progress_and_state() {
    let sandbox = Sandbox::new();
    let checkout = sandbox.0.join("checkout");
    fs::create_dir_all(&checkout).unwrap();
    let link = sandbox.0.join("link");
    std::os::unix::fs::symlink(&checkout, &link).unwrap();
    let parent = sandbox
        .run(
            &[
                "issue",
                "add",
                "--title",
                "parent",
                "--criterion",
                "c",
                "--worktree-path",
                link.to_str().unwrap(),
                "--assignee",
                "claude",
            ],
            None,
        )
        .trim()
        .to_string();
    let sub = |title: &str| {
        let args = ["issue", "add", "--title", title, "--parent", &parent];
        sandbox.run(&args, None).trim().to_string()
    };
    let (first, _second) = (sub("first"), sub("second"));
    sandbox.run(&["issue", "start", &first], None);
    sandbox.run(&["issue", "close", &first], None);

    let state = sandbox.state();
    let real = fs::canonicalize(&checkout).unwrap();
    assert_eq!(
        state["issues"][&first]["worktree_path"],
        real.to_str().unwrap()
    );
    let shown = sandbox.run(&["query", ""], None);
    let lines: Vec<&str> = shown.lines().collect();
    assert_eq!(lines.len(), 4, "{shown}");
    assert!(
        lines[0]
            .contains("parent  progress:1/2  [type:issue state:in_progress pr:none priority:p2]"),
        "{shown}"
    );
    assert!(
        lines[2].contains("first  [type:issue state:done"),
        "{shown}"
    );
    assert!(
        lines[3].contains("second  [type:issue state:todo"),
        "{shown}"
    );
}

#[test]
fn approving_a_plan_notifies_coordinator_with_newly_ready_issues_once() {
    let sb = Sandbox::new();
    fs::write(
        sb.0.join("config.toml"),
        "[forges.\"github.com\"]\ncli = \"gh\"\n\n[coordinator]\ntarget = \"coord:p1\"\n",
    )
    .unwrap();
    let plan = sb
        .run(
            &[
                "issue",
                "add",
                "--title",
                "Plan feature",
                "--criterion",
                "human approves",
            ],
            None,
        )
        .trim()
        .to_string();
    let child = sb
        .run(
            &[
                "issue",
                "add",
                "--title",
                "Build feature",
                "--criterion",
                "tests pass",
                "--check",
                "1=true",
                "--blocked-by",
                &plan,
                "--priority",
                "p0",
            ],
            None,
        )
        .trim()
        .to_string();

    sb.run(&["approve", &plan], None);
    let prompts = fs::read_to_string(sb.0.join("prompts")).unwrap();
    assert!(prompts.starts_with("coord:p1 "), "{prompts}");
    assert!(prompts.contains(&format!("ready=[{child}]")), "{prompts}");

    // Calling notify-coordinator again on the same latest event is deduplicated
    sb.run(&["notify-coordinator", &plan], None);
    let prompts_after = fs::read_to_string(sb.0.join("prompts")).unwrap();
    assert_eq!(prompts_after.lines().count(), 1, "{prompts_after}");
}

#[test]
fn cleanup_refuses_dirty_or_incomplete_worktrees_and_removes_merged_clean_ones() {
    let sb = Sandbox::new();
    let wt = sb.0.join("wt-clean");
    fs::create_dir_all(&wt).unwrap();
    let wt_str = wt.to_str().unwrap();

    // Stub herdr to accept `worktree remove` and git to report clean vs dirty via marker file
    let custom_herdr = STUB_HERDR.replace(
        "*) exit 1 ;;",
        "\"worktree remove\") echo \"removed $3\" >> \"@ROOT@/removed\" ;;\n*) exit 1 ;;",
    );
    fs::write(
        sb.0.join("herdr"),
        custom_herdr.replace("@ROOT@", sb.0.to_str().unwrap()),
    )
    .unwrap();
    fs::set_permissions(sb.0.join("herdr"), fs::Permissions::from_mode(0o755)).unwrap();

    let custom_git = format!(
        "#!/bin/sh\nif [ \"$3\" = \"status\" ]; then\n  if [ -f \"{}/dirty\" ]; then echo \" M file.rs\"; fi\n  exit 0\nfi\nexit 0\n",
        sb.0.to_str().unwrap()
    );
    fs::write(sb.0.join("git"), custom_git).unwrap();
    fs::set_permissions(sb.0.join("git"), fs::Permissions::from_mode(0o755)).unwrap();

    let issue = sb
        .run(
            &[
                "issue",
                "add",
                "--title",
                "Ship change",
                "--criterion",
                "tests pass",
                "--worktree-path",
                wt_str,
                "--branch",
                "feat",
                "--pr",
                "https://github.com/o/r/pull/1",
            ],
            None,
        )
        .trim()
        .to_string();

    // Incomplete issue must be refused
    let err = sb.output(&["cleanup", &issue], None);
    assert!(!err.status.success());

    // Mark criterion verified + PR merged so issue is Done
    sb.run(
        &[
            "verify",
            "--criterion",
            &format!("{issue}#1"),
            "--method",
            "cargo test",
            "--evidence",
            "exit:0",
            "--tier",
            "verified",
            "--verdict",
            "verified",
        ],
        None,
    );
    sb.run(&["observe", "pr", "--issue", &issue, "merged"], None);

    // Dirty worktree must be refused
    fs::write(sb.0.join("dirty"), "1").unwrap();
    let dirty_err = sb.output(&["cleanup", &issue], None);
    assert!(!dirty_err.status.success());
    assert!(
        String::from_utf8_lossy(&dirty_err.stderr).contains("uncommitted changes"),
        "{}",
        String::from_utf8_lossy(&dirty_err.stderr)
    );

    // Clean + merged worktree is removed and recorded as absent
    fs::remove_file(sb.0.join("dirty")).unwrap();
    sb.run(&["cleanup", &issue], None);
    let removed = fs::read_to_string(sb.0.join("removed")).unwrap();
    assert!(removed.contains("wt-clean"), "{removed}");
}
