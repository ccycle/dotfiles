use std::env;
use std::io::{self, BufRead, Read, Write};
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::process::{Command, Stdio};
use std::thread;
use std::time::Duration;

use herdr_pr_state::{herdr_bin, run_cmd};
use unicode_width::UnicodeWidthChar;

use crate::ingest;
use daglite_core::cli::today;
use daglite_core::model::{
    Issue, IssueStatus, Question, Requester, Session, Snapshot, TreeNode, word,
};
use daglite_core::query::{self, Shown};
use daglite_core::store::{Store, database_path};

pub const START_QUERY: &str = "@human";
pub const DEFER_KEY: &str = "ctrl-x";
pub const APPROVE_KEY: &str = "ctrl-o";
pub const ANSWER_KEY: &str = "ctrl-r";

fn issue_of<'a>(nodes: &'a [TreeNode], node: &'a TreeNode) -> &'a str {
    let mut current = node;
    while let Some(parent) = current.parent.as_ref() {
        match nodes.iter().find(|n| n.id == *parent) {
            Some(up) => current = up,
            None => break,
        }
    }
    &current.id
}

fn own_issue<'a>(snap: &Snapshot, nodes: &'a [TreeNode], node: &'a TreeNode) -> &'a str {
    let mut current = node;
    while !snap.issues.contains_key(&current.id) {
        match nodes
            .iter()
            .find(|n| Some(&n.id) == current.parent.as_ref())
        {
            Some(up) => current = up,
            None => break,
        }
    }
    &current.id
}

fn open_question<'a>(snap: &'a Snapshot, node: &str, issue: &str) -> &'a str {
    let open = |q: &&Question| q.answer.is_none();
    snap.questions
        .get(node)
        .filter(open)
        .or_else(|| {
            snap.questions
                .values()
                .filter(open)
                .find(|q| q.issue_id == issue)
        })
        .map_or("", |q| &q.id)
}

fn marker(status: &IssueStatus) -> &'static str {
    match status {
        IssueStatus::NeedsHuman { .. } => "HUMAN ",
        IssueStatus::InProgress => "ACTIVE",
        IssueStatus::InReview => "REVIEW",
        IssueStatus::Ready => "READY ",
        IssueStatus::Blocked { .. } => "BLOCK ",
        IssueStatus::Deferred => "DEFER ",
        IssueStatus::Completed => "DONE  ",
        IssueStatus::Stale => "STALE ",
    }
}

fn session_label(session: &Session) -> String {
    match &session.model {
        Some(model) => format!("{}/{model}", session.harness),
        None => session.harness.clone(),
    }
}

fn truncate(text: &str, columns: usize) -> String {
    let mut used = 0;
    let mut cut = 0;
    let mut text: String = text
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    for (at, c) in text.char_indices() {
        used += c.width().unwrap_or(0);
        if used < columns {
            cut = at + c.len_utf8();
        }
        if used > columns {
            text.truncate(cut);
            text.push('…');
            break;
        }
    }
    text
}

fn outcome_word(node: &TreeNode) -> &'static str {
    let has = |suffix: &str| node.attrs.iter().any(|a| a.ends_with(suffix));
    if has(":passed") {
        "PASS  "
    } else if has(":failed") {
        "FAIL  "
    } else if has(":inconclusive") {
        "UNSURE"
    } else {
        "------"
    }
}

fn summary(snap: &Snapshot, node: &TreeNode) -> String {
    let id = &node.id;
    if snap.questions.contains_key(id) {
        let open = node.attrs.iter().any(|a| a == "open");
        let tag = if open { "Q:OPEN" } else { "Q:DONE" };
        format!("{tag} {}", node.label)
    } else {
        format!("{} {}", outcome_word(node), node.label)
    }
}

fn pane_line(snap: &Snapshot, shown: &Shown, width: usize) -> String {
    let node = shown.node;
    let mark = if shown.matched { "*" } else { " " };
    let indent = "  ".repeat(node.depth);
    let Some(issue) = snap.issues.get(&node.id) else {
        let line = format!("{mark} {indent}{}", summary(snap, node));
        return truncate(&line, width);
    };
    let mut line = format!(
        "{mark} {indent}{} {} {}",
        marker(&snap.status_of(&node.id)),
        word(issue.priority),
        issue.title
    );
    if let Some((done, total)) = snap.progress(&node.id) {
        line.push_str(&format!("  {done}/{total}"));
    }
    if let Some(session) = issue.sessions.last() {
        line.push_str(&format!("  {}", session_label(session)));
    }
    line
}

pub fn lines(snap: &Snapshot, nodes: &[TreeNode], text: &str, width: usize) -> Vec<String> {
    match query::parse(text) {
        Ok(parsed) => query::filter(nodes, &parsed)
            .iter()
            .map(|s| {
                let top = issue_of(nodes, s.node);
                let issue = own_issue(snap, nodes, s.node);
                let question = open_question(snap, &s.node.id, issue);
                format!(
                    "{top}\t{}\t{issue}\t{question}\t{}",
                    s.node.id,
                    pane_line(snap, s, width)
                )
            })
            .collect(),
        Err(error) => vec![format!("\t\t\t\t{error}")],
    }
}

pub fn selected_issue(line: &str) -> Option<&str> {
    line.split_once('\t')
        .map(|(issue, _)| issue)
        .filter(|i| !i.is_empty())
}

fn shell_quote(text: &str) -> String {
    format!("'{}'", text.replace('\'', r"'\''"))
}

fn store_lines(store: &Store, text: &str, width: usize) -> Vec<String> {
    match store.snapshot() {
        Ok(snap) => lines(&snap, &snap.nodes(today()), text, width),
        Err(error) => vec![format!("\t\t\t\t{error}")],
    }
}

fn list_width(fzf_columns: usize) -> usize {
    let preview = fzf_columns / 2;
    let border_and_pointer = 4;
    fzf_columns.saturating_sub(preview + border_and_pointer)
}

pub fn print_lines(store: &Store, text: &str) -> Result<(), String> {
    let columns = env::var("FZF_COLUMNS")
        .ok()
        .and_then(|c| c.parse().ok())
        .ok_or("FZF_COLUMNS is not a number; pane-lines is run by the pane's fzf")?;
    for line in store_lines(store, text, list_width(columns)) {
        println!("{line}");
    }
    Ok(())
}

fn session_details(session: &Session) -> String {
    let mut text = session.harness.clone();
    for (key, value) in [("model", &session.model), ("session", &session.session_id)] {
        if let Some(value) = value {
            text.push_str(&format!("  {key}: {value}"));
        }
    }
    text
}

fn issue_preview(snap: &Snapshot, nodes: &[TreeNode], id: &str) -> String {
    let issue = &snap.issues[id];
    let mut text = format!("{}\n\n", issue.title);
    if let Some(description) = &issue.description {
        text.push_str(&format!("{description}\n\n"));
    }
    let requested_by = match &issue.requested_by {
        Requester::Human => "human".into(),
        Requester::Agent(session) => session_details(session),
    };
    let sessions: Vec<String> = issue.sessions.iter().map(session_details).collect();
    let blocked_by: Vec<&str> = issue
        .blocked_by
        .iter()
        .filter_map(|b| snap.issues.get(b).map(|i| i.title.as_str()))
        .collect();
    let fields = [
        ("status", Some(snap.status_of(id).name().to_string())),
        ("requested by", Some(requested_by)),
        (
            "sessions",
            Some(sessions.join(", ")).filter(|s| !s.is_empty()),
        ),
        ("worktree", issue.worktree_path.clone()),
        ("pull request", issue.links.pull_request.clone()),
        (
            "artifacts",
            Some(issue.links.artifact.join(", ")).filter(|a| !a.is_empty()),
        ),
        ("due", issue.due_date.clone()),
        (
            "blocked by",
            Some(blocked_by.join(", ")).filter(|b| !b.is_empty()),
        ),
    ];
    for (key, value) in fields {
        if let Some(value) = value {
            text.push_str(&format!("{key}: {value}\n"));
        }
    }
    if !issue.checks.is_empty() {
        text.push_str("\nacceptance checks:\n");
        for check in &issue.checks {
            let outcome = check.outcome.map_or("pending".into(), word);
            match &check.note {
                Some(note) => {
                    text.push_str(&format!("  [{outcome}] {} ({note})\n", check.description))
                }
                None => text.push_str(&format!("  [{outcome}] {}\n", check.description)),
            }
        }
    }
    if let Some(node) = nodes.iter().find(|n| n.id == id) {
        text.push_str(&format!("\nattributes: {}\n", node.attrs.join(" ")));
    }
    text
}

pub fn preview(snap: &Snapshot, nodes: &[TreeNode], id: &str) -> String {
    let Some(node) = nodes.iter().find(|n| n.id == id) else {
        return String::new();
    };
    if snap.issues.contains_key(id) {
        return issue_preview(snap, nodes, id);
    }
    let issue = own_issue(snap, nodes, node);
    let mut text = format!("{}\nattributes: {}\n", node.label, node.attrs.join(" "));
    if snap.issues.contains_key(issue) {
        text.push_str(&format!(
            "\nin issue:\n{}",
            issue_preview(snap, nodes, issue)
        ));
    }
    text
}

pub fn print_preview(store: &Store, id: &str) -> Result<(), String> {
    let snap = store.snapshot()?;
    print!("{}", preview(&snap, &snap.nodes(today()), id));
    Ok(())
}

pub fn open() -> Result<(), String> {
    open_entrypoint("view")
}

pub fn open_entrypoint(entrypoint: &str) -> Result<(), String> {
    let plugin = env::var("HERDR_PLUGIN_ID")
        .map_err(|_| "HERDR_PLUGIN_ID is not set; run this as a herdr plugin action")?;
    let args = [
        "plugin",
        "pane",
        "open",
        "--plugin",
        &plugin,
        "--entrypoint",
        entrypoint,
        "--focus",
    ];
    let output =
        run_cmd(&herdr_bin(), &args, None, 10).ok_or("herdr plugin pane open: did not run")?;
    if !output.success() {
        return Err(format!(
            "herdr plugin pane open: {}{}",
            output.stdout, output.stderr
        ));
    }
    Ok(())
}

fn post_to_fzf(socket: &Path, action: &str) {
    for _ in 0..100 {
        if let Ok(mut stream) = UnixStream::connect(socket) {
            let request = format!(
                "POST / HTTP/1.1\r\nHost: fzf\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{action}",
                action.len()
            );
            if stream.write_all(request.as_bytes()).is_ok() {
                let _ = stream.read_to_string(&mut String::new());
            }
            return;
        }
        thread::sleep(Duration::from_millis(20));
    }
}

fn reconcile_then_reload(socket: &Path, reload: &str, header: &str) {
    let reconciled = database_path()
        .and_then(|path| Store::open(&path))
        .and_then(|mut store| ingest::reconcile(&mut store, None));
    let action = match reconciled {
        Ok(()) => reload.to_string(),
        Err(error) => format!(
            "{reload}+change-header:{header}  reconcile failed: {}",
            error.replace('\n', " ")
        ),
    };
    post_to_fzf(socket, &action);
}

fn header() -> String {
    format!(
        "enter: jump  {DEFER_KEY}: defer  esc: close\n{APPROVE_KEY}: approve  {ANSWER_KEY}: answer"
    )
}

fn key_binds(me: &str, reload: &str) -> [String; 3] {
    let answer = format!(
        "[ -n {{4}} ] && {me} pane-preview {{4}} | sed '/^attributes: /q' \
         && printf 'answer: ' && read -r answer && [ -n \"$answer\" ] \
         && {me} question answer {{4}} --actor human --answer=\"$answer\""
    );
    [
        format!("--bind={DEFER_KEY}:execute-silent({me} issue defer {{1}})+{reload}"),
        format!("--bind={APPROVE_KEY}:execute-silent({me} issue approve {{3}})+{reload}"),
        format!("--bind={ANSWER_KEY}:execute({answer})+{reload}"),
    ]
}

pub fn pane(store: &Store) -> Result<(), String> {
    let me = env::current_exe().map_err(|e| e.to_string())?;
    let me = shell_quote(&me.to_string_lossy());
    let reload = format!("reload({me} pane-lines {{q}})");
    let header = header();
    let socket = env::temp_dir().join(format!("daglite-{}.sock", ulid::Ulid::new()));
    let mut args = vec![
        "--ansi".into(),
        "--disabled".into(),
        "--no-sort".into(),
        "--layout=reverse".into(),
        "--delimiter=\t".into(),
        "--with-nth=5..".into(),
        format!("--listen={}", socket.display()),
        format!("--query={START_QUERY}"),
        "--prompt=query> ".into(),
        format!("--header={header}"),
        format!("--preview={me} pane-preview {{2}}"),
        "--preview-window=right,50%,wrap".into(),
        format!("--bind=start:{reload}"),
        format!("--bind=change:{reload}"),
        format!("--bind=resize:{reload}"),
    ];
    args.extend(key_binds(&me, &reload));
    let fzf = Command::new("fzf")
        .args(&args)
        .stdout(Stdio::piped())
        .spawn()
        .map_err(|e| format!("fzf: {e}"))?;
    let listen = socket.clone();
    thread::spawn(move || reconcile_then_reload(&listen, &reload, &header));
    let output = fzf.wait_with_output().map_err(|e| format!("fzf: {e}"))?;
    let _ = std::fs::remove_file(&socket);
    let chosen = String::from_utf8_lossy(&output.stdout);
    let Some(issue) = selected_issue(chosen.trim_end_matches('\n')) else {
        return Ok(());
    };
    if let Err(error) = jump(store, issue) {
        eprintln!("daglite: {error}\npress enter to close");
        let _ = io::stdout().flush();
        let _ = io::stdin().lock().read_line(&mut String::new());
    }
    Ok(())
}

#[derive(Debug, PartialEq)]
pub(crate) enum Jump {
    FocusAgent {
        pane: String,
    },
    Resume {
        worktree: String,
        session_id: String,
    },
    FocusWorkspace {
        workspace: String,
    },
    Refuse(String),
}

fn resumable(issue: &Issue, worktree_exists: bool) -> Result<Jump, String> {
    let worktree = issue
        .worktree_path
        .as_ref()
        .ok_or("no recorded worktree".to_string())?;
    if !worktree_exists {
        return Err(format!("its worktree {worktree} is gone"));
    }
    let session = issue
        .sessions
        .last()
        .ok_or("no recorded agent session".to_string())?;
    if session.harness != "claude" {
        return Err(format!(
            "its {} session cannot be resumed (only claude is supported)",
            session.harness
        ));
    }
    let session_id = session
        .session_id
        .as_ref()
        .ok_or("its claude session has no session id".to_string())?;
    Ok(Jump::Resume {
        worktree: worktree.clone(),
        session_id: session_id.clone(),
    })
}

pub(crate) fn decide(
    id: &str,
    issue: &Issue,
    open: ingest::OpenFor,
    worktree_exists: bool,
) -> Jump {
    if let Some(pane) = open.agent {
        return Jump::FocusAgent { pane };
    }
    match (resumable(issue, worktree_exists), open.workspace) {
        (Ok(resume), _) => resume,
        (Err(_), Some(workspace)) => Jump::FocusWorkspace { workspace },
        (Err(why), None) => Jump::Refuse(format!(
            "issue {id} has no live agent or open workspace, and {why}"
        )),
    }
}

fn herdr_focus(args: &[&str]) -> Result<(), String> {
    let command = format!("herdr {}", args.join(" "));
    let output = run_cmd(&herdr_bin(), args, None, 5).ok_or(format!("{command}: did not run"))?;
    match output.success() {
        true => Ok(()),
        false => Err(format!("{command}: {}{}", output.stdout, output.stderr)),
    }
}

pub fn jump(store: &Store, issue: &str) -> Result<(), String> {
    let snap = store.snapshot()?;
    let record = snap
        .issues
        .get(issue)
        .ok_or(format!("issue {issue} does not exist"))?;
    let open = ingest::open_for(&snap, issue)?;
    let exists = record
        .worktree_path
        .as_deref()
        .is_some_and(|path| Path::new(path).is_dir());
    match decide(issue, record, open, exists) {
        Jump::FocusAgent { pane } => herdr_focus(&["agent", "focus", &pane]),
        Jump::Resume {
            worktree,
            session_id,
        } => {
            let repository = record.links.repository.as_deref();
            let pane = ingest::resume_claude(repository, &worktree, &session_id)?;
            herdr_focus(&["agent", "focus", &pane])
        }
        Jump::FocusWorkspace { workspace } => herdr_focus(&["workspace", "focus", &workspace]),
        Jump::Refuse(why) => Err(why),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use daglite_core::model::{
        Actor, CheckGate, CheckInput, CheckOutcome, ExternalLinks, IssuePatch, Priority,
    };

    fn claude() -> Session {
        Session {
            harness: "claude".into(),
            model: Some("opus".into()),
            session_id: Some("s-123".into()),
        }
    }

    fn fixture() -> (std::path::PathBuf, String, String, String, Snapshot) {
        let dir = env::temp_dir().join(format!("daglite-view-test-{}", ulid::Ulid::new()));
        let mut store = Store::open(&dir.join("daglite.db")).unwrap();
        let root = store
            .create_issue(
                Actor::Agent,
                Requester::Agent(Session {
                    harness: "pi".into(),
                    model: None,
                    session_id: Some("s-9".into()),
                }),
                "Fix the login redirect".into(),
                vec![
                    CheckInput {
                        description: "login e2e passes".into(),
                        gate: CheckGate::Agent,
                    },
                    CheckInput {
                        description: "docs updated".into(),
                        gate: CheckGate::Agent,
                    },
                ],
                IssuePatch {
                    description: Some("Prod sends users to the staging callback.".into()),
                    worktree_path: Some("/w/login".into()),
                    priority: Some(Priority::P1),
                    due_date: Some("2027-01-05".into()),
                    links: ExternalLinks {
                        pull_request: Some("https://forge.example/o/r/pulls/7".into()),
                        ..ExternalLinks::default()
                    },
                    ..IssuePatch::default()
                },
            )
            .unwrap();
        store.attach_session(Actor::Agent, &root, claude()).unwrap();
        let child = store
            .create_issue(
                Actor::Human,
                Requester::Human,
                "Reproduce".into(),
                vec![],
                IssuePatch {
                    parent_id: Some(root.clone()),
                    ..IssuePatch::default()
                },
            )
            .unwrap();
        store.close_issue(Actor::Human, &child).unwrap();
        store
            .set_check_outcome(
                Actor::Agent,
                &format!("{root}#1"),
                CheckOutcome::Passed,
                Some("npm run e2e: abc123".into()),
            )
            .unwrap();
        let question = store
            .ask_question(Actor::Agent, &root, "Which callback URL?".into())
            .unwrap();
        let snap = store.snapshot().unwrap();
        (dir, root, child, question, snap)
    }

    #[test]
    fn pane_lines_are_short_and_carry_no_attribute_bracket() {
        let (dir, root, child, question, snap) = fixture();
        let all = lines(&snap, &snap.nodes(today()), "", 80);
        assert!(all.iter().all(|l| !l.contains("[type:")), "{all:#?}");
        assert_eq!(
            all[0],
            format!(
                "{root}\t{root}\t{root}\t{question}\t* HUMAN  p1 Fix the login redirect  1/1  claude/opus"
            )
        );
        assert!(
            all.contains(&format!(
                "{root}\t{child}\t{child}\t\t*   DONE   p2 Reproduce"
            )),
            "{all:#?}"
        );
        assert!(
            all.contains(&format!(
                "{root}\t{root}#2\t{root}\t{question}\t*   ------ docs updated"
            )),
            "{all:#?}"
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn the_query_still_matches_attributes_not_on_the_line() {
        let (dir, root, _, question, snap) = fixture();
        let nodes = snap.nodes(today());
        assert_eq!(lines(&snap, &nodes, "priority:p1 type:issue", 80).len(), 1);
        assert_eq!(
            lines(&snap, &nodes, "outcome:pending", 80)[1],
            format!("{root}\t{root}#2\t{root}\t{question}\t*   ------ docs updated")
        );
        assert_eq!(
            lines(&snap, &nodes, "priority:p3", 80),
            Vec::<String>::new()
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn the_preview_shows_requester_sessions_and_acceptance_checks() {
        let (dir, root, child, _, snap) = fixture();
        let nodes = snap.nodes(today());
        let text = preview(&snap, &nodes, &root);
        assert!(text.contains("status: needs_human\n"), "{text}");
        assert!(text.contains("requested by: pi  session: s-9\n"), "{text}");
        assert!(
            text.contains("sessions: claude  model: opus  session: s-123\n"),
            "{text}"
        );
        assert!(text.contains("worktree: /w/login\n"), "{text}");
        assert!(
            text.contains("pull request: https://forge.example/o/r/pulls/7\n"),
            "{text}"
        );
        assert!(
            text.contains("  [passed] login e2e passes (npm run e2e: abc123)\n"),
            "{text}"
        );
        assert!(text.contains("  [pending] docs updated\n"), "{text}");

        let check_preview = preview(&snap, &nodes, &format!("{root}#2"));
        assert!(
            check_preview.starts_with("docs updated\nattributes: type:check"),
            "{check_preview}"
        );
        assert!(
            check_preview.contains("\nin issue:\nFix the login redirect\n"),
            "{check_preview}"
        );
        let sub = preview(&snap, &nodes, &child);
        assert!(sub.contains("worktree: /w/login\n"), "{sub}");
        assert!(sub.contains("requested by: human\n"), "{sub}");
        assert_eq!(preview(&snap, &nodes, ""), "");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn an_unfinished_query_shows_its_error_and_selects_nothing() {
        let (dir, _, _, _, snap) = fixture();
        let shown = lines(&snap, &snap.nodes(today()), "status:needs_human |", 80);
        assert_eq!(shown.len(), 1);
        assert!(shown[0].contains("expected a term"), "{shown:?}");
        assert_eq!(selected_issue(&shown[0]), None);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn selecting_any_line_picks_its_top_level_issue() {
        let (dir, root, _, _, snap) = fixture();
        for line in lines(&snap, &snap.nodes(today()), "", 80) {
            assert_eq!(selected_issue(&line), Some(root.as_str()));
        }
        assert_eq!(selected_issue(""), None);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_long_check_is_cut_to_the_width_and_kept_whole_in_the_preview() {
        for text in ["a".repeat(200), "日本語の完了条件".repeat(25)] {
            let dir = env::temp_dir().join(format!("daglite-trunc-{}", ulid::Ulid::new()));
            let mut store = Store::open(&dir.join("daglite.db")).unwrap();
            let id = store
                .create_issue(
                    Actor::Human,
                    Requester::Human,
                    "t".into(),
                    vec![CheckInput {
                        description: text.clone(),
                        gate: CheckGate::Agent,
                    }],
                    IssuePatch::default(),
                )
                .unwrap();
            let snap = store.snapshot().unwrap();
            let nodes = snap.nodes(today());
            for width in [40, 41] {
                let shown = lines(&snap, &nodes, "type:check", width);
                let line = shown[1].rsplit('\t').next().unwrap();
                assert!(line.starts_with("*   ------ "), "{line}");
                assert!(line.ends_with('…'), "{line}");
                let used = unicode_width::UnicodeWidthStr::width(line);
                assert!((width - 1..=width).contains(&used), "{used}: {line}");
            }
            assert!(preview(&snap, &nodes, &format!("{id}#1")).contains(&text));
            std::fs::remove_dir_all(dir).unwrap();
        }
    }

    #[test]
    fn text_that_fits_is_not_cut() {
        assert_eq!(truncate("abc", 3), "abc");
        assert_eq!(truncate("abcd", 3), "ab…");
        assert_eq!(truncate("a\nb", 3), "a b");
    }

    #[test]
    fn every_kind_of_node_leads_with_its_status() {
        let (dir, root, _, question, snap) = fixture();
        let shown = lines(&snap, &snap.nodes(today()), "", 80);
        assert!(
            shown.contains(&format!(
                "{root}\t{question}\t{root}\t{question}\t*   Q:OPEN Which callback URL?"
            )),
            "{shown:#?}"
        );
        assert!(
            shown.contains(&format!(
                "{root}\t{root}#1\t{root}\t{question}\t*   PASS   login e2e passes (npm run e2e: abc123)"
            )),
            "{shown:#?}"
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn the_header_lists_the_keys_that_approve_and_answer() {
        let header = header();
        assert!(header.contains("ctrl-o: approve"), "{header}");
        assert!(header.contains("ctrl-r: answer"), "{header}");
        let [_, approve, answer] = key_binds("daglite", "reload(x)");
        assert_eq!(
            approve,
            "--bind=ctrl-o:execute-silent(daglite issue approve {3})+reload(x)"
        );
        assert!(answer.starts_with("--bind=ctrl-r:execute("), "{answer}");
        assert!(
            answer.contains("daglite question answer {4} --actor human --answer=\"$answer\")"),
            "{answer}"
        );
    }

    fn resumable() -> Issue {
        let (_, root, _, _, snap) = fixture();
        snap.issues[&root].clone()
    }

    fn nothing_open() -> ingest::OpenFor {
        ingest::OpenFor::default()
    }

    fn refusal(issue: &Issue, worktree_exists: bool) -> String {
        match decide("I", issue, nothing_open(), worktree_exists) {
            Jump::Refuse(why) => why,
            other => panic!("expected a refusal, got {other:?}"),
        }
    }

    #[test]
    fn a_live_agent_is_focused_even_when_its_session_could_be_resumed() {
        let open = ingest::OpenFor {
            workspace: Some("w1".into()),
            agent: Some("w1:p7".into()),
        };
        assert_eq!(
            decide("I", &resumable(), open, true),
            Jump::FocusAgent {
                pane: "w1:p7".into()
            }
        );
    }

    #[test]
    fn a_closed_claude_agent_is_resumed_in_its_worktree_by_the_newest_session() {
        let mut issue = resumable();
        issue.sessions.insert(
            0,
            Session {
                session_id: Some("old".into()),
                ..claude()
            },
        );
        let resume = Jump::Resume {
            worktree: "/w/login".into(),
            session_id: "s-123".into(),
        };
        assert_eq!(decide("I", &issue, nothing_open(), true), resume);
        let open = ingest::OpenFor {
            workspace: Some("w1".into()),
            agent: None,
        };
        assert_eq!(decide("I", &issue, open, true), resume);
    }

    #[test]
    fn an_open_workspace_is_focused_when_its_agent_cannot_be_resumed() {
        let mut issue = resumable();
        issue.sessions[0].harness = "pi".into();
        let open = ingest::OpenFor {
            workspace: Some("w1".into()),
            agent: None,
        };
        assert_eq!(
            decide("I", &issue, open, true),
            Jump::FocusWorkspace {
                workspace: "w1".into()
            }
        );
    }

    #[test]
    fn each_refusal_names_its_reason() {
        let mut issue = resumable();
        let prefix = "issue I has no live agent or open workspace, and";
        assert_eq!(
            refusal(&issue, false),
            format!("{prefix} its worktree /w/login is gone")
        );
        issue.sessions[0].session_id = None;
        assert_eq!(
            refusal(&issue, true),
            format!("{prefix} its claude session has no session id")
        );
        issue.sessions[0].harness = "pi".into();
        assert_eq!(
            refusal(&issue, true),
            format!("{prefix} its pi session cannot be resumed (only claude is supported)")
        );
        issue.sessions.clear();
        assert_eq!(
            refusal(&issue, true),
            format!("{prefix} no recorded agent session")
        );
        issue.worktree_path = None;
        assert_eq!(
            refusal(&issue, true),
            format!("{prefix} no recorded worktree")
        );
    }

    #[test]
    fn shell_quote_survives_quotes() {
        assert_eq!(shell_quote("/a b/it's"), r"'/a b/it'\''s'");
    }
}
