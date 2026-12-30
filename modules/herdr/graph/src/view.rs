use std::env;
use std::io::{self, BufRead, Read, Write};
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::process::{Command, Stdio};
use std::thread;
use std::time::Duration;

use herdr_pr_state::{herdr_bin, run_cmd};

use crate::event::{AgentRef, Requester};
use crate::fold::{IssueState, Node, State, word};
use crate::ingest;
use crate::query::{self, Shown};
use crate::store::{Store, database_path};

pub const START_QUERY: &str = "@human";
pub const ACK_KEY: &str = "ctrl-x";

fn issue_of<'a>(nodes: &'a [Node], node: &'a Node) -> &'a str {
    let mut current = node;
    while let Some(parent) = current.parent.as_ref() {
        match nodes.iter().find(|n| n.id == *parent) {
            Some(up) => current = up,
            None => break,
        }
    }
    &current.id
}

fn marker(state: IssueState) -> &'static str {
    match state {
        IssueState::Todo => "todo",
        IssueState::InProgress => "work",
        IssueState::WaitingHuman => "WAIT",
        IssueState::Review => "revw",
        IssueState::Done => "done",
        IssueState::Stale => "stal",
    }
}

fn agent(agent: &AgentRef) -> String {
    match &agent.model {
        Some(model) => format!("{}/{model}", agent.harness),
        None => agent.harness.clone(),
    }
}

fn pane_line(state: &State, shown: &Shown) -> String {
    let node = shown.node;
    let mark = if shown.matched { "*" } else { " " };
    let indent = "  ".repeat(node.depth);
    let Some(issue) = state.issues.get(&node.id) else {
        return format!("{mark} {indent}{}", node.label);
    };
    let mut line = format!(
        "{mark} {indent}{} {} {}",
        marker(state.issue_state(&node.id)),
        word(issue.priority),
        issue.title
    );
    if let Some((done, total)) = state.progress(&node.id) {
        line.push_str(&format!("  {done}/{total}"));
    }
    if let Some(assignee) = &issue.assignee {
        line.push_str(&format!("  {}", agent(assignee)));
    }
    line
}

pub fn lines(state: &State, nodes: &[Node], text: &str) -> Vec<String> {
    match query::parse(text) {
        Ok(parsed) => query::filter(nodes, &parsed)
            .iter()
            .map(|s| {
                let issue = issue_of(nodes, s.node);
                format!("{issue}\t{}\t{}", s.node.id, pane_line(state, s))
            })
            .collect(),
        Err(error) => vec![format!("\t\t{error}")],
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

fn store_lines(store: &Store, text: &str) -> Vec<String> {
    match store.events().and_then(|events| State::fold(&events)) {
        Ok(state) => lines(&state, &state.nodes(today()), text),
        Err(error) => vec![format!("\t\t{error}")],
    }
}

pub fn print_lines(store: &Store, text: &str) {
    for line in store_lines(store, text) {
        println!("{line}");
    }
}

fn agent_details(agent: &AgentRef) -> String {
    let mut text = agent.harness.clone();
    for (key, value) in [("model", &agent.model), ("session", &agent.session)] {
        if let Some(value) = value {
            text.push_str(&format!("  {key}: {value}"));
        }
    }
    text
}

fn issue_preview(state: &State, nodes: &[Node], id: &str) -> String {
    let issue = &state.issues[id];
    let mut text = format!("{}\n\n", issue.title);
    if let Some(description) = &issue.description {
        text.push_str(&format!("{description}\n\n"));
    }
    let requested_by = match &issue.requested_by {
        Requester::Human => "human".into(),
        Requester::Agent(agent) => agent_details(agent),
    };
    let blocked_by: Vec<&str> = issue
        .blocked_by
        .iter()
        .map(|b| state.issues[b].title.as_str())
        .collect();
    let fields = [
        ("state", Some(word(state.issue_state(id)))),
        ("requested by", Some(requested_by)),
        ("assignee", issue.assignee.as_ref().map(agent_details)),
        ("worktree", issue.worktree_path.clone()),
        ("PR", issue.links.pr.clone()),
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
    if !issue.completion_criteria.is_empty() {
        text.push_str("\ncompletion criteria:\n");
        for criterion in &issue.completion_criteria {
            let verdict = criterion.verdict.map_or("no verdict".into(), |v| {
                serde_json::to_value(v)
                    .ok()
                    .and_then(|v| v.as_str().map(String::from))
                    .unwrap_or_default()
            });
            text.push_str(&format!("  [{verdict}] {}\n", criterion.text));
        }
    }
    if let Some(node) = nodes.iter().find(|n| n.id == id) {
        text.push_str(&format!("\nattributes: {}\n", node.attrs.join(" ")));
    }
    text
}

pub fn preview(state: &State, nodes: &[Node], id: &str) -> String {
    let Some(node) = nodes.iter().find(|n| n.id == id) else {
        return String::new();
    };
    if state.issues.contains_key(id) {
        return issue_preview(state, nodes, id);
    }
    let mut issue = node.parent.as_deref();
    while let Some(up) = issue.filter(|up| !state.issues.contains_key(*up)) {
        issue = nodes
            .iter()
            .find(|n| n.id == up)
            .and_then(|n| n.parent.as_deref());
    }
    let mut text = format!("{}\nattributes: {}\n", node.label, node.attrs.join(" "));
    if let Some(issue) = issue {
        text.push_str(&format!(
            "\nin issue:\n{}",
            issue_preview(state, nodes, issue)
        ));
    }
    text
}

pub fn print_preview(store: &Store, id: &str) -> Result<(), String> {
    let state = State::fold(&store.events()?)?;
    print!("{}", preview(&state, &state.nodes(today()), id));
    Ok(())
}

pub fn today() -> chrono::NaiveDate {
    chrono::Local::now().date_naive()
}

pub fn open() -> Result<(), String> {
    let plugin = env::var("HERDR_PLUGIN_ID")
        .map_err(|_| "HERDR_PLUGIN_ID is not set; run this as a herdr plugin action")?;
    let args = [
        "plugin",
        "pane",
        "open",
        "--plugin",
        &plugin,
        "--entrypoint",
        "view",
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

pub fn pane(store: &Store) -> Result<(), String> {
    let me = env::current_exe().map_err(|e| e.to_string())?;
    let me = shell_quote(&me.to_string_lossy());
    let reload = format!("reload({me} pane-lines {{q}})");
    let header = format!("enter: jump  {ACK_KEY}: ack  esc: close");
    let socket = env::temp_dir().join(format!("herdr-graph-{}.sock", ulid::Ulid::new()));
    let args = [
        "--ansi".into(),
        "--disabled".into(),
        "--no-sort".into(),
        "--layout=reverse".into(),
        "--delimiter=\t".into(),
        "--with-nth=3..".into(),
        format!("--listen={}", socket.display()),
        format!("--query={START_QUERY}"),
        "--prompt=query> ".into(),
        format!("--header={header}"),
        format!("--preview={me} pane-preview {{2}}"),
        "--preview-window=right,50%,wrap".into(),
        format!("--bind=start:{reload}"),
        format!("--bind=change:{reload}"),
        format!("--bind={ACK_KEY}:execute-silent({me} ack {{1}})+{reload}"),
    ];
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
        eprintln!("herdr-graph: {error}\npress enter to close");
        let _ = io::stdout().flush();
        let _ = io::stdin().lock().read_line(&mut String::new());
    }
    Ok(())
}

pub fn jump(store: &Store, issue: &str) -> Result<(), String> {
    let state = State::fold(&store.events()?)?;
    let mut listed = ingest::WorktreesByRoot::default();
    for workspace in ingest::workspaces()? {
        if ingest::owner(&state, &workspace, &mut listed)?.as_deref() == Some(issue) {
            let id = workspace.workspace_id;
            let output = run_cmd(&herdr_bin(), &["workspace", "focus", &id], None, 5)
                .ok_or("herdr workspace focus: did not run")?;
            return match output.success() {
                true => Ok(()),
                false => Err(format!(
                    "herdr workspace focus {id}: {}{}",
                    output.stdout, output.stderr
                )),
            };
        }
    }
    Err(format!("issue {issue} has no open herdr workspace"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::event::{
        Body, By, Criterion, Event, IssueFields, Links, Priority, Target, Tier, Verdict,
    };

    fn claude() -> AgentRef {
        AgentRef {
            harness: "claude".into(),
            model: Some("opus".into()),
            session: Some("s-123".into()),
        }
    }

    fn state() -> State {
        let bodies = [
            Body::IssueCreated {
                requested_by: Requester::Agent(AgentRef {
                    harness: "pi".into(),
                    model: None,
                    session: Some("s-9".into()),
                }),
                completion_criteria: vec![
                    Criterion {
                        text: "login e2e passes".into(),
                        check: None,
                    },
                    Criterion {
                        text: "docs updated".into(),
                        check: None,
                    },
                ],
                fields: IssueFields {
                    title: Some("Fix the login redirect".into()),
                    description: Some("Prod sends users to the staging callback.".into()),
                    assignee: Some(claude()),
                    worktree_path: Some("/w/login".into()),
                    priority: Some(Priority::P1),
                    due_date: Some("2027-01-05".into()),
                    links: Links {
                        pr: Some("https://forge.example/o/r/pulls/7".into()),
                        ..Links::default()
                    },
                    ..IssueFields::default()
                },
            },
            Body::IssueCreated {
                requested_by: Requester::Human,
                completion_criteria: vec![],
                fields: IssueFields {
                    title: Some("Reproduce".into()),
                    parent: Some("e0".into()),
                    ..IssueFields::default()
                },
            },
            Body::IssueClosed { issue: "e1".into() },
            Body::VerificationRecorded {
                target: Target::Criterion("e0#1".into()),
                method: "npm run e2e".into(),
                evidence: "abc123".into(),
                tier: Tier::Verified,
                verdict: Verdict::Verified,
                reason: None,
            },
            Body::AskOpened {
                issue: "e0".into(),
                ask: "Which callback URL?".into(),
            },
        ];
        let events: Vec<Event> = bodies
            .into_iter()
            .enumerate()
            .map(|(n, body)| Event {
                id: format!("e{n}"),
                ts: format!("e{n}"),
                by: By::Agent,
                body,
            })
            .collect();
        State::fold(&events).unwrap()
    }

    fn shown(text: &str) -> Vec<String> {
        let state = state();
        lines(&state, &state.nodes(today()), text)
    }

    #[test]
    fn pane_lines_are_short_and_carry_no_attribute_bracket() {
        let all = shown("");
        assert!(all.iter().all(|l| !l.contains("[type:")), "{all:#?}");
        assert_eq!(
            all[0],
            "e0\te0\t* WAIT p1 Fix the login redirect  1/1  claude/opus"
        );
        assert!(
            all.contains(&"e0\te1\t*   done p2 Reproduce".to_string()),
            "{all:#?}"
        );
        assert!(
            all.contains(&"e0\te0#2\t*   docs updated".to_string()),
            "{all:#?}"
        );
    }

    #[test]
    fn the_query_still_matches_attributes_not_on_the_line() {
        assert_eq!(shown("priority:p1 type:issue").len(), 1);
        assert_eq!(shown("verdict:none")[1], "e0\te0#2\t*   docs updated");
        assert_eq!(shown("priority:p3"), Vec::<String>::new());
    }

    #[test]
    fn the_preview_shows_who_asked_who_works_and_the_criteria_verdicts() {
        let state = state();
        let text = preview(&state, &state.nodes(today()), "e0");
        assert_eq!(
            text,
            "Fix the login redirect\n\
             \n\
             Prod sends users to the staging callback.\n\
             \n\
             state: waiting_human\n\
             requested by: pi  session: s-9\n\
             assignee: claude  model: opus  session: s-123\n\
             worktree: /w/login\n\
             PR: https://forge.example/o/r/pulls/7\n\
             due: 2027-01-05\n\
             \n\
             completion criteria:\n  \
             [VERIFIED] login e2e passes\n  \
             [no verdict] docs updated\n\
             \n\
             attributes: type:issue state:waiting_human pr:none priority:p1\n"
        );
    }

    #[test]
    fn the_preview_of_a_node_inside_an_issue_shows_that_issue_too() {
        let state = state();
        let nodes = state.nodes(today());
        let text = preview(&state, &nodes, "e0#2");
        assert!(text.starts_with("docs updated\nattributes: type:criterion verdict:none\n\nin issue:\nFix the login redirect\n"), "{text}");
        let sub = preview(&state, &nodes, "e1");
        assert!(sub.contains("worktree: /w/login\n"), "{sub}");
        assert!(sub.contains("requested by: human\n"), "{sub}");
        assert_eq!(preview(&state, &nodes, ""), "");
    }

    #[test]
    fn an_unfinished_query_shows_its_error_and_selects_nothing() {
        let shown = shown("state:waiting_human |");
        assert_eq!(shown.len(), 1);
        assert!(shown[0].contains("expected a term"), "{shown:?}");
        assert_eq!(selected_issue(&shown[0]), None);
    }

    #[test]
    fn selecting_any_line_picks_its_top_level_issue() {
        for line in shown("") {
            assert_eq!(selected_issue(&line), Some("e0"));
        }
        assert_eq!(selected_issue(""), None);
    }

    #[test]
    fn a_store_the_fold_cannot_read_shows_its_error_as_a_line() {
        let dir = env::temp_dir().join(format!("herdr-graph-view-{}", ulid::Ulid::new()));
        let path = dir.join("events.db");
        let store = Store::open(&path).unwrap();
        rusqlite::Connection::open(&path)
            .unwrap()
            .execute(
                "INSERT INTO events VALUES ('01FUTURE', 't', 'agent', 'from_a_newer_build', '{}')",
                [],
            )
            .unwrap();
        let shown = store_lines(&store, START_QUERY);
        std::fs::remove_dir_all(dir).unwrap();
        assert_eq!(shown.len(), 1, "{shown:?}");
        assert!(shown[0].contains("from_a_newer_build"), "{shown:?}");
        assert_eq!(selected_issue(&shown[0]), None);
    }

    #[test]
    fn shell_quote_survives_quotes() {
        assert_eq!(shell_quote("/a b/it's"), r"'/a b/it'\''s'");
    }
}
