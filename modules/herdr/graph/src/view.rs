use std::env;
use std::io::{self, BufRead, Write};
use std::process::{Command, Stdio};

use herdr_pr_state::{herdr_bin, run_cmd};

use crate::fold::{Node, State};
use crate::ingest;
use crate::query;
use crate::store::Store;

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

pub fn lines(nodes: &[Node], text: &str) -> Vec<String> {
    match query::parse(text) {
        Ok(parsed) => query::filter(nodes, &parsed)
            .iter()
            .map(|s| format!("{}\t{}", issue_of(nodes, s.node), query::line(s)))
            .collect(),
        Err(error) => vec![format!("\t{error}")],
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
        Ok(state) => lines(&state.nodes(today()), text),
        Err(error) => vec![format!("\t{error}")],
    }
}

pub fn print_lines(store: &Store, text: &str) {
    for line in store_lines(store, text) {
        println!("{line}");
    }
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

pub fn pane(store: &mut Store) -> Result<(), String> {
    if let Err(error) = ingest::reconcile(store, None) {
        eprintln!("herdr-graph: reconcile: {error}");
    }
    let me = env::current_exe().map_err(|e| e.to_string())?;
    let me = shell_quote(&me.to_string_lossy());
    let reload = format!("reload({me} pane-lines {{q}})");
    let args = [
        "--ansi".into(),
        "--disabled".into(),
        "--no-sort".into(),
        "--layout=reverse".into(),
        "--delimiter=\t".into(),
        "--with-nth=2..".into(),
        format!("--query={START_QUERY}"),
        "--prompt=query> ".into(),
        format!("--header=enter: jump to workspace  {ACK_KEY}: ack issue  esc: close"),
        format!("--bind=start:{reload}"),
        format!("--bind=change:{reload}"),
        format!("--bind={ACK_KEY}:execute-silent({me} ack {{1}})+{reload}"),
    ];
    let output = Command::new("fzf")
        .args(&args)
        .stdout(Stdio::piped())
        .output()
        .map_err(|e| format!("fzf: {e}"))?;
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
    for workspace in ingest::workspaces()? {
        if ingest::owner(&state, &workspace)?.as_deref() == Some(issue) {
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

    fn node(id: &str, parent: Option<&str>, depth: usize, attrs: &str) -> Node {
        Node {
            id: id.into(),
            parent: parent.map(Into::into),
            depth,
            label: format!("title {id}"),
            refs: vec![],
            attrs: attrs.split_whitespace().map(Into::into).collect(),
        }
    }

    fn nodes() -> Vec<Node> {
        vec![
            node("t1", None, 0, "type:issue state:in_progress"),
            node("a1", Some("t1"), 1, "type:attempt"),
            node("h1", Some("a1"), 2, "type:hypothesis open"),
            node("t2", None, 0, "type:issue state:waiting_human"),
        ]
    }

    #[test]
    fn lines_render_the_query_tree_under_issue_ids() {
        assert_eq!(
            lines(&nodes(), "open"),
            [
                "t1\t  title t1  [type:issue state:in_progress]",
                "t1\t    title a1  [type:attempt]",
                "t1\t*     title h1  [type:hypothesis open]",
            ]
        );
        assert_eq!(
            lines(&nodes(), START_QUERY),
            ["t2\t* title t2  [type:issue state:waiting_human]"]
        );
    }

    #[test]
    fn an_unfinished_query_shows_its_error_and_selects_nothing() {
        let shown = lines(&nodes(), "state:waiting_human |");
        assert_eq!(shown.len(), 1);
        assert!(shown[0].contains("expected a term"), "{shown:?}");
        assert_eq!(selected_issue(&shown[0]), None);
    }

    #[test]
    fn selecting_any_line_picks_its_issue() {
        for line in lines(&nodes(), "open") {
            assert_eq!(selected_issue(&line), Some("t1"));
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
