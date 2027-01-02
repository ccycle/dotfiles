use fancy_regex::Regex;
use serde_json::{Value, json};
use std::io::{BufRead, BufReader, IsTerminal, Write};
use std::os::unix::net::UnixStream;
use std::os::unix::process::CommandExt;
use std::path::PathBuf;
use std::process::{Command, ExitCode, Stdio};

const SELF_COMMAND: &str = "herdr-command-palette";
const CATEGORIES: [&str; 4] = ["global", "workspaces / tabs", "panes", "custom"];
const BOLD: &str = "\x1b[1m";
const DIM: &str = "\x1b[2m";
const RESET: &str = "\x1b[0m";
const COLUMN_GAP: usize = 2;
const FZF_CHROME_WIDTH: usize = 3;
const STACKED_INDENT: &str = "    ";
const HEADER_ID: &str = "header";

enum Failure {
    Eof,
    Message(String),
}

type Result<T> = std::result::Result<T, Failure>;

fn fail<T>(message: impl Into<String>) -> Result<T> {
    Err(Failure::Message(message.into()))
}

impl From<std::io::Error> for Failure {
    fn from(error: std::io::Error) -> Self {
        Failure::Message(error.to_string())
    }
}

fn env(name: &str) -> Result<String> {
    std::env::var(name).or_else(|_| fail(format!("'{name}'")))
}

fn env_stripped(name: &str) -> String {
    std::env::var(name).unwrap_or_default().trim().to_string()
}

fn resolve_config_path() -> PathBuf {
    let env_path = env_stripped("HERDR_CONFIG_PATH");
    if !env_path.is_empty() {
        return PathBuf::from(env_path);
    }
    PathBuf::from(std::env::var("HOME").unwrap_or_default()).join(".config/herdr/config.toml")
}

fn python_str(value: &toml::Value) -> String {
    match value {
        toml::Value::String(s) => s.clone(),
        toml::Value::Boolean(true) => "True".to_string(),
        toml::Value::Boolean(false) => "False".to_string(),
        other => other.to_string(),
    }
}

fn format_key_label(raw_key: &toml::Value) -> String {
    match raw_key {
        toml::Value::Array(items) => items
            .iter()
            .map(|item| python_str(item).trim().to_string())
            .filter(|item| !item.is_empty())
            .collect::<Vec<_>>()
            .join(" / "),
        other => python_str(other).trim().to_string(),
    }
}

fn sanitize_cell(text: &str) -> String {
    text.replace('\t', " ")
        .replace("\r\n", "\n")
        .split_terminator(['\n', '\r', '\x0b', '\x0c', '\x1c', '\x1d', '\x1e', '\u{85}', '\u{2028}', '\u{2029}'])
        .collect::<Vec<_>>()
        .join(" ")
        .trim()
        .to_string()
}

fn herdr_bin() -> String {
    let configured = env_stripped("HERDR_BIN_PATH");
    if configured.is_empty() { "herdr".to_string() } else { configured }
}

fn call(method: &str, params: Value) -> Result<Value> {
    let mut stream = UnixStream::connect(env("HERDR_SOCKET_PATH")?)?;
    stream.write_all(format!("{}\n", json!({"id": method, "method": method, "params": params})).as_bytes())?;
    let mut line = String::new();
    BufReader::new(&stream).read_line(&mut line)?;
    let response: Value = serde_json::from_str(&line).or_else(|e| fail(e.to_string()))?;
    if let Some(error) = response.get("error") {
        return fail(format!("{method}: {}", error["message"].as_str().unwrap_or_default()));
    }
    Ok(response["result"].clone())
}

fn input(prompt: &str) -> Result<String> {
    print!("{prompt}");
    std::io::stdout().flush()?;
    let mut line = String::new();
    if std::io::stdin().read_line(&mut line)? == 0 {
        return Err(Failure::Eof);
    }
    Ok(line.strip_suffix('\n').unwrap_or(&line).to_string())
}

fn with_text(prompt: &str, action: impl FnOnce(String) -> Result<Value>) -> Result<()> {
    let text = input(&format!("{prompt}: "))?.trim().to_string();
    if !text.is_empty() {
        action(text)?;
    }
    Ok(())
}

fn confirmed(question: &str, action: impl FnOnce() -> Result<Value>) -> Result<()> {
    if input(&format!("{question} [y/N] "))?.trim().to_lowercase() == "y" {
        action()?;
    }
    Ok(())
}

fn neighbour(ids: &[String], current: &str, step: isize) -> Result<String> {
    let Some(index) = ids.iter().position(|id| id == current) else {
        return fail(format!("'{current}' is not in list"));
    };
    Ok(ids[(index as isize + step).rem_euclid(ids.len() as isize) as usize].clone())
}

fn ids(list: &Value, key: &str, filter: impl Fn(&Value) -> bool) -> Vec<String> {
    list.as_array()
        .into_iter()
        .flatten()
        .filter(|item| filter(item))
        .filter_map(|item| item[key].as_str().map(String::from))
        .collect()
}

fn focus_tab(step: isize) -> Result<Value> {
    let tabs = call("tab.list", json!({"workspace_id": env("HERDR_ACTIVE_WORKSPACE_ID")?}))?;
    let ids = ids(&tabs["tabs"], "tab_id", |_| true);
    call("tab.focus", json!({"tab_id": neighbour(&ids, &env("HERDR_ACTIVE_TAB_ID")?, step)?}))
}

fn cycle_pane(step: isize) -> Result<Value> {
    let tab_id = env("HERDR_ACTIVE_TAB_ID")?;
    let panes = call("pane.list", json!({}))?;
    let ids = ids(&panes["panes"], "pane_id", |pane| pane["tab_id"].as_str() == Some(tab_id.as_str()));
    call("pane.focus", json!({"pane_id": neighbour(&ids, &env("HERDR_ACTIVE_PANE_ID")?, step)?}))
}

fn pane_call(method: &str, extra: Value) -> Result<Value> {
    let mut params = json!({"pane_id": env("HERDR_ACTIVE_PANE_ID")?});
    if let (Some(map), Value::Object(extra)) = (params.as_object_mut(), extra) {
        map.extend(extra);
    }
    call(method, params)
}

const BUILTIN_ACTIONS: [(&str, &str, &str); 24] = [
    ("reload_config", "global", "reload config"),
    ("new_workspace", "workspaces / tabs", "new workspace"),
    ("new_worktree", "workspaces / tabs", "new worktree"),
    ("remove_worktree", "workspaces / tabs", "remove worktree"),
    ("rename_workspace", "workspaces / tabs", "rename workspace"),
    ("close_workspace", "workspaces / tabs", "close workspace"),
    ("new_tab", "workspaces / tabs", "new tab"),
    ("rename_tab", "workspaces / tabs", "rename tab"),
    ("previous_tab", "workspaces / tabs", "previous tab"),
    ("next_tab", "workspaces / tabs", "next tab"),
    ("close_tab", "workspaces / tabs", "close tab"),
    ("split_vertical", "panes", "split pane vertically"),
    ("split_horizontal", "panes", "split pane horizontally"),
    ("close_pane", "panes", "close pane"),
    ("rename_pane", "panes", "rename pane"),
    ("edit_scrollback", "panes", "edit scrollback"),
    ("clear_pane", "panes", "clear pane"),
    ("zoom", "panes", "zoom pane"),
    ("focus_pane_left", "panes", "focus pane left"),
    ("focus_pane_down", "panes", "focus pane down"),
    ("focus_pane_up", "panes", "focus pane up"),
    ("focus_pane_right", "panes", "focus pane right"),
    ("cycle_pane_next", "panes", "next pane"),
    ("cycle_pane_previous", "panes", "previous pane"),
];

fn run_builtin(action: &str) -> Result<()> {
    let workspace = || env("HERDR_ACTIVE_WORKSPACE_ID");
    let tab = || env("HERDR_ACTIVE_TAB_ID");
    match action {
        "reload_config" => call("server.reload_config", json!({})).map(drop),
        "new_workspace" => call("workspace.create", json!({"source_workspace_id": workspace()?, "focus": true})).map(drop),
        "new_worktree" => with_text("new branch name", |text| {
            call("worktree.create", json!({"workspace_id": workspace()?, "branch": text, "focus": true}))
        }),
        "remove_worktree" => confirmed("remove this worktree checkout?", || {
            call("worktree.remove", json!({"workspace_id": workspace()?}))
        }),
        "rename_workspace" => with_text("new workspace name", |text| {
            call("workspace.rename", json!({"workspace_id": workspace()?, "label": text}))
        }),
        "close_workspace" => {
            confirmed("close this workspace?", || call("workspace.close", json!({"workspace_id": workspace()?})))
        }
        "new_tab" => call("tab.create", json!({"workspace_id": workspace()?, "focus": true})).map(drop),
        "rename_tab" => with_text("new tab name", |text| call("tab.rename", json!({"tab_id": tab()?, "label": text}))),
        "previous_tab" => focus_tab(-1).map(drop),
        "next_tab" => focus_tab(1).map(drop),
        "close_tab" => confirmed("close this tab?", || call("tab.close", json!({"tab_id": tab()?}))),
        "split_vertical" | "split_horizontal" => {
            let direction = if action == "split_vertical" { "right" } else { "down" };
            let pane = env("HERDR_ACTIVE_PANE_ID")?;
            call("pane.split", json!({"target_pane_id": pane, "direction": direction, "focus": true})).map(drop)
        }
        "close_pane" => confirmed("close this pane?", || pane_call("pane.close", json!({}))),
        "rename_pane" => with_text("new pane name", |text| pane_call("pane.rename", json!({"label": text}))),
        "edit_scrollback" => pane_call("pane.edit_scrollback", json!({})).map(drop),
        "clear_pane" => pane_call("pane.clear", json!({})).map(drop),
        "zoom" => pane_call("pane.zoom", json!({})).map(drop),
        "focus_pane_left" | "focus_pane_down" | "focus_pane_up" | "focus_pane_right" => {
            let direction = action.trim_start_matches("focus_pane_");
            pane_call("pane.focus_direction", json!({"direction": direction})).map(drop)
        }
        "cycle_pane_next" => cycle_pane(1).map(drop),
        "cycle_pane_previous" => cycle_pane(-1).map(drop),
        other => fail(format!("'{other}'")),
    }
}

struct Entry {
    key: String,
    kind: String,
    description: String,
    command: String,
    category: &'static str,
}

fn load_default_keys() -> Result<Vec<(String, toml::Value)>> {
    let output = Command::new(herdr_bin()).arg("--default-config").stderr(Stdio::piped()).output()?;
    if !output.status.success() {
        return fail(format!(
            "Command '['{}', '--default-config']' returned non-zero exit status {}.",
            herdr_bin(),
            output.status.code().unwrap_or(-1)
        ));
    }
    let pattern = Regex::new(r#"(?m)^# (\w+) = "([^"]*)""#).expect("the default key pattern is valid");
    let text = String::from_utf8_lossy(&output.stdout);
    Ok(pattern
        .captures_iter(&text)
        .flatten()
        .map(|c| (c[1].to_string(), toml::Value::String(c[2].to_string())))
        .collect())
}

fn load_builtin_entries(configured_keys: &toml::Table) -> Result<Vec<Entry>> {
    let defaults = load_default_keys()?;
    let mut entries = Vec::new();
    for (action, category, description) in BUILTIN_ACTIONS.iter() {
        let key = configured_keys
            .get(*action)
            .or_else(|| defaults.iter().rev().find(|(name, _)| name == action).map(|(_, value)| value));
        let Some(key) = key else {
            return fail(format!("'{action}'"));
        };
        entries.push(Entry {
            key: sanitize_cell(&format_key_label(key)),
            kind: "builtin".to_string(),
            description: description.to_string(),
            command: action.to_string(),
            category,
        });
    }
    Ok(entries)
}

fn load_entries(config_path: &PathBuf) -> Result<Vec<Entry>> {
    if !config_path.is_file() {
        return fail(format!("herdr config not found: {}", config_path.display()));
    }
    let data: toml::Table = std::fs::read_to_string(config_path)?.parse().or_else(|e: toml::de::Error| fail(e.to_string()))?;
    let empty = toml::Table::new();
    let keys = data.get("keys").and_then(toml::Value::as_table).unwrap_or(&empty);
    let mut entries = Vec::new();
    for item in keys.get("command").and_then(toml::Value::as_array).into_iter().flatten() {
        let field = |name: &str| item.get(name).map(python_str);
        let command = field("command").unwrap_or_default();
        if command.trim().is_empty() || command.contains(SELF_COMMAND) {
            continue;
        }
        let kind = field("type").unwrap_or_else(|| "shell".to_string()).trim().to_string();
        let kind = if kind.is_empty() { "shell".to_string() } else { kind };
        let key = sanitize_cell(&item.get("key").map(format_key_label).unwrap_or_default());
        let described = item.get("description").filter(|d| d.as_str() != Some("")).map(python_str).unwrap_or_default();
        let mut description = sanitize_cell(&described);
        if description.is_empty() {
            description = sanitize_cell(&command);
        }
        entries.push(Entry { key, kind, description, command, category: "custom" });
    }
    let mut all = load_builtin_entries(keys)?;
    all.extend(entries);
    Ok(all)
}

fn wrap_chunks(text: &str) -> Vec<String> {
    let word_separator = Regex::new(
        r#"(?x)
        ( [ \t\n\r\x0b\x0c]+
        | (?<=[\w!"'&.,?]) -{2,} (?=\w)
        | [^ \t\n\r\x0b\x0c]+? (?:
              -(?: (?<=[^\d\W]{2}-) | (?<=[^\d\W]-[^\d\W]-))
              (?= [^\d\W] -? [^\d\W])
            | (?=[ \t\n\r\x0b\x0c]|\z)
            | (?<=[\w!"'&.,?]) (?=-{2,}\w)
            )
        )"#,
    )
    .expect("the textwrap word separator is valid");
    let mut chunks = Vec::new();
    let mut last = 0;
    for found in word_separator.find_iter(text).flatten() {
        chunks.push(text[last..found.start()].to_string());
        chunks.push(found.as_str().to_string());
        last = found.end();
    }
    chunks.push(text[last..].to_string());
    chunks.into_iter().filter(|c| !c.is_empty()).collect()
}

fn text_fill(text: &str, width: usize, indent: &str) -> String {
    let munged: String = text.chars().map(|c| if c.is_whitespace() && c.is_ascii() { ' ' } else { c }).collect();
    let mut chunks: Vec<String> = wrap_chunks(&munged);
    chunks.reverse();
    let len = |s: &str| s.chars().count();
    let mut lines: Vec<String> = Vec::new();
    while !chunks.is_empty() {
        let mut cur_line: Vec<String> = Vec::new();
        let mut cur_len = 0;
        let available = width as isize - len(indent) as isize;
        if chunks.last().is_some_and(|c| c.trim().is_empty()) && !lines.is_empty() {
            chunks.pop();
        }
        while let Some(chunk) = chunks.last() {
            let l = len(chunk);
            if (cur_len + l) as isize <= available {
                cur_len += l;
                cur_line.push(chunks.pop().expect("checked non-empty"));
            } else {
                break;
            }
        }
        if chunks.last().is_some_and(|c| len(c) as isize > available) {
            let space_left = if available < 1 { 1 } else { (available - cur_len as isize).max(0) as usize };
            let chunk: Vec<char> = chunks.last().expect("checked non-empty").chars().collect();
            let mut end = space_left;
            if chunk.len() > space_left {
                if let Some(hyphen) = chunk[..space_left.min(chunk.len())].iter().rposition(|&c| c == '-') {
                    if hyphen > 0 && chunk[..hyphen].iter().any(|&c| c != '-') {
                        end = hyphen + 1;
                    }
                }
            }
            let end = end.min(chunk.len());
            cur_line.push(chunk[..end].iter().collect());
            *chunks.last_mut().expect("checked non-empty") = chunk[end..].iter().collect();
        }
        if cur_line.last().is_some_and(|c| c.trim().is_empty()) {
            cur_line.pop();
        }
        if !cur_line.is_empty() {
            lines.push(format!("{indent}{}", cur_line.concat()));
        }
    }
    lines.join("\n")
}

fn format_rows(entries: &[Entry], columns: usize) -> Vec<String> {
    if entries.is_empty() {
        return Vec::new();
    }
    let len = |s: &str| s.chars().count();
    let key_width = entries.iter().map(|e| len(&e.key)).max().unwrap_or(0);
    let desc_width = entries.iter().map(|e| len(&e.description)).max().unwrap_or(0);
    let text_width = columns as isize - FZF_CHROME_WIDTH as isize;
    let stacked = (key_width + COLUMN_GAP + desc_width) as isize > text_width;
    let mut rows = Vec::new();
    for category in CATEGORIES {
        let members: Vec<(usize, &Entry)> = entries.iter().enumerate().filter(|(_, e)| e.category == category).collect();
        if members.is_empty() {
            continue;
        }
        let spacer = if rows.is_empty() { "" } else { "\n" };
        rows.push(format!("{HEADER_ID}\t{spacer}\t{DIM}{category}{RESET}"));
        for (index, entry) in members {
            let key = format!("{BOLD}{}{RESET}", entry.key);
            let body = if stacked {
                format!("{key}\n{}", text_fill(&entry.description, text_width.max(0) as usize, STACKED_INDENT))
            } else {
                let padding = " ".repeat(key_width + COLUMN_GAP - len(&entry.key));
                format!("{key}{padding}{}", entry.description)
            };
            rows.push(format!("{index}\t{body}"));
        }
    }
    rows
}

fn terminal_columns() -> usize {
    if let Some(columns) = std::env::var("COLUMNS").ok().and_then(|c| c.parse::<i64>().ok()).filter(|&c| c > 0) {
        return columns as usize;
    }
    let mut size: libc::winsize = unsafe { std::mem::zeroed() };
    if unsafe { libc::ioctl(libc::STDOUT_FILENO, libc::TIOCGWINSZ, &mut size) } == 0 && size.ws_col > 0 {
        return size.ws_col as usize;
    }
    80
}

fn pick_entry(entries: &[Entry]) -> Result<Option<usize>> {
    let rows = format_rows(entries, terminal_columns());
    let enter = format!("--bind=enter:transform:case {{1}} in {HEADER_ID}) echo ignore;; *) echo accept;; esac");
    let mut child = Command::new("fzf")
        .args([
            "--read0",
            "--ansi",
            "--wrap",
            "--height=100%",
            "--layout=reverse",
            "--wrap-sign=    ",
            "--border=none",
            "--header=commands",
            "--header-first",
            "--prompt=/ ",
            "--ghost=filter by command or shortcut",
            "--info=hidden",
            "--pointer=",
            "--footer=enter run · esc close",
            "--delimiter=\t",
            "--with-nth=2..",
            "--nth=1",
            "--tabstop=1",
            "--bind=load:pos(2)",
            &enter,
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()?;
    let input = rows.join("\0");
    let mut stdin = child.stdin.take().expect("stdin is piped");
    let writer = std::thread::spawn(move || {
        let _ = stdin.write_all(input.as_bytes());
    });
    let output = child.wait_with_output()?;
    let _ = writer.join();
    match output.status.code() {
        Some(1 | 130) => return Ok(None),
        Some(0) => {}
        code => return fail(format!("fzf exited with status {}", code.unwrap_or(-1))),
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    let selected = stdout.trim();
    if selected.is_empty() {
        return Ok(None);
    }
    let row_id = selected.split('\t').next().unwrap_or_default();
    if row_id == HEADER_ID {
        return Ok(None);
    }
    match row_id.parse::<usize>() {
        Ok(index) if index < entries.len() => Ok(Some(index)),
        Ok(_) => fail("list index out of range"),
        Err(_) => fail(format!("invalid literal for int() with base 10: '{row_id}'")),
    }
}

fn execute_entry(entry: &Entry) -> Result<()> {
    match entry.kind.as_str() {
        "builtin" => run_builtin(&entry.command),
        "shell" => {
            let mut command = Command::new("/bin/sh");
            command.args(["-c", &entry.command]).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
            unsafe {
                command.pre_exec(|| {
                    libc::setsid();
                    Ok(())
                });
            }
            command.spawn()?;
            Ok(())
        }
        "plugin_action" => {
            let status = Command::new(herdr_bin()).args(["plugin", "action", "invoke", &entry.command]).status()?;
            if !status.success() {
                return fail(format!(
                    "Command '['{}', 'plugin', 'action', 'invoke', '{}']' returned non-zero exit status {}.",
                    herdr_bin(),
                    entry.command,
                    status.code().unwrap_or(-1)
                ));
            }
            Ok(())
        }
        "popup" | "pane" => Err(Command::new("/bin/sh").args(["-c", &entry.command]).exec().into()),
        other => fail(format!("unsupported command type: {other}")),
    }
}

fn run() -> Result<ExitCode> {
    let entries = load_entries(&resolve_config_path())?;
    if std::env::args().count() != 1 {
        eprintln!("usage: {SELF_COMMAND}");
        return Ok(ExitCode::from(2));
    }
    if let Some(index) = pick_entry(&entries)? {
        execute_entry(&entries[index])?;
    }
    Ok(ExitCode::SUCCESS)
}

extern "C" fn exit_quietly(_: libc::c_int) {
    unsafe { libc::_exit(0) };
}

fn main() -> ExitCode {
    unsafe { libc::signal(libc::SIGINT, exit_quietly as *const () as libc::sighandler_t) };
    match run() {
        Ok(code) => code,
        Err(Failure::Eof) => ExitCode::SUCCESS,
        Err(Failure::Message(message)) => {
            eprintln!("command-palette: {message}");
            if std::io::stdin().is_terminal() {
                let _ = input("press enter to close");
            }
            ExitCode::from(1)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fill_matches_python_textwrap() {
        assert_eq!(text_fill("toggle reviewr", 27, "    "), "    toggle reviewr");
        assert_eq!(
            text_fill("open the long-running background job viewer", 20, "    "),
            "    open the long-\n    running\n    background job\n    viewer"
        );
        assert_eq!(text_fill("abcdefghijklmnopqrstuvwxyz", 10, "    "), "    abcdef\n    ghijkl\n    mnopqr\n    stuvwx\n    yz");
        assert_eq!(text_fill("a  b   c-d-e well-known thing", 12, "    "), "    a  b\n    c-d-e\n    well-\n    known\n    thing");
    }

    #[test]
    fn sanitize_matches_python_splitlines() {
        assert_eq!(sanitize_cell("a\r\nb\rc\n\nd"), "a b c  d");
    }
}
