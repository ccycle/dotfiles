use serde_json::{Value, json};
use std::ffi::CStr;
use std::fs::{self, File, OpenOptions};
use std::io::{BufRead, BufReader, Read, Seek, Write};
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::process::{Command, ExitCode};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const STACK_LIMIT: usize = 200;
const EXPECTED_EVENT_TTL_SECONDS: f64 = 5.0;
const RECONNECT_SECONDS: u64 = 2;
const USAGE: &str = "usage: herdr-focus-history watch|back|forward";

enum Failure {
    Recoverable(String),
    Fatal(String),
}

type Result<T> = std::result::Result<T, Failure>;

fn recoverable<T>(message: impl Into<String>) -> Result<T> {
    Err(Failure::Recoverable(message.into()))
}

impl From<std::io::Error> for Failure {
    fn from(error: std::io::Error) -> Self {
        Failure::Recoverable(error.to_string())
    }
}

impl From<serde_json::Error> for Failure {
    fn from(error: serde_json::Error) -> Self {
        Failure::Recoverable(error.to_string())
    }
}

fn now() -> f64 {
    SystemTime::now().duration_since(UNIX_EPOCH).expect("the clock is after 1970").as_secs_f64()
}

struct History {
    stack: Vec<String>,
    index: i64,
    expected: Vec<(String, f64)>,
    clock: Box<dyn Fn() -> f64>,
}

impl History {
    fn new(clock: Box<dyn Fn() -> f64>) -> History {
        History { stack: Vec::new(), index: -1, expected: Vec::new(), clock }
    }

    fn from_json(value: &Value, clock: Box<dyn Fn() -> f64>) -> Result<History> {
        let mut history = History::new(clock);
        if let Some(stack) = value.get("stack") {
            history.stack = serde_json::from_value(stack.clone())?;
        }
        if let Some(index) = value.get("index") {
            history.index = serde_json::from_value(index.clone())?;
        }
        if let Some(expected) = value.get("expected") {
            history.expected = serde_json::from_value(expected.clone())?;
        }
        Ok(history)
    }

    fn to_json(&self) -> Value {
        json!({"stack": self.stack, "index": self.index, "expected": self.expected})
    }

    fn expect(&mut self, pane_id: &str) {
        self.expected.push((pane_id.to_string(), (self.clock)() + EXPECTED_EVENT_TTL_SECONDS));
    }

    fn consume_expected(&mut self, pane_id: &str) -> bool {
        let now = (self.clock)();
        self.expected.retain(|(_, deadline)| *deadline > now);
        match self.expected.iter().position(|(pane, _)| pane == pane_id) {
            Some(position) => {
                self.expected.remove(position);
                true
            }
            None => false,
        }
    }

    fn visit(&mut self, pane_id: &str) {
        if self.consume_expected(pane_id) {
            return;
        }
        if self.index >= 0 && self.stack[self.index as usize] == pane_id {
            return;
        }
        self.stack.truncate((self.index + 1) as usize);
        self.stack.push(pane_id.to_string());
        let excess = self.stack.len().saturating_sub(STACK_LIMIT);
        self.stack.drain(..excess);
        self.index = self.stack.len() as i64 - 1;
    }

    fn step(&mut self, direction: i64, is_alive: impl Fn(&str) -> bool) -> Option<String> {
        let mut i = self.index + direction;
        while 0 <= i && i < self.stack.len() as i64 {
            if is_alive(&self.stack[i as usize]) {
                self.index = i;
                return Some(self.stack[i as usize].clone());
            }
            i += direction;
        }
        None
    }
}

fn home() -> PathBuf {
    PathBuf::from(std::env::var("HOME").expect("HOME is set for a launchd agent and a keybinding"))
}

fn with_locked_history<T>(reset: bool, body: impl FnOnce(&mut History) -> Result<T>) -> Result<T> {
    let state_file = home().join(".local/state/herdr/focus-history.json");
    fs::create_dir_all(state_file.parent().expect("the state file has a parent"))?;
    let mut file: File = OpenOptions::new().read(true).write(true).create(true).truncate(false).open(&state_file)?;
    file.lock()?;
    let mut raw = String::new();
    file.read_to_string(&mut raw)?;
    let mut history = if !raw.is_empty() && !reset {
        History::from_json(&serde_json::from_str(&raw)?, Box::new(now))?
    } else {
        History::new(Box::new(now))
    };
    let result = body(&mut history)?;
    file.set_len(0)?;
    file.rewind()?;
    file.write_all(history.to_json().to_string().as_bytes())?;
    Ok(result)
}

fn socket_path() -> Result<String> {
    let result = Command::new("herdr").args(["status", "server"]).output()?;
    for line in String::from_utf8_lossy(&result.stdout).lines() {
        let fields: Vec<&str> = line.split_whitespace().collect();
        if fields.len() == 2 && fields[0] == "socket:" {
            return Ok(fields[1].to_string());
        }
    }
    recoverable(format!(
        "no socket path in 'herdr status server': {}",
        String::from_utf8_lossy(&result.stderr).trim()
    ))
}

fn connect(request: Value) -> Result<BufReader<UnixStream>> {
    let mut stream = UnixStream::connect(socket_path()?)?;
    stream.write_all(format!("{request}\n").as_bytes())?;
    Ok(BufReader::new(stream))
}

fn read_json_line(stream: &mut BufReader<UnixStream>) -> Result<Option<Value>> {
    let mut line = String::new();
    if stream.read_line(&mut line)? == 0 {
        return Ok(None);
    }
    Ok(Some(serde_json::from_str(&line)?))
}

fn call(method: &str, params: Value) -> Result<Value> {
    let mut stream = connect(json!({"id": method, "method": method, "params": params}))?;
    let response = read_json_line(&mut stream)?.unwrap_or(Value::Null);
    if let Some(error) = response.get("error") {
        return recoverable(format!("{method}: {error}"));
    }
    Ok(response["result"].clone())
}

fn pane_ids_and_focused() -> Result<(Vec<String>, Vec<String>)> {
    let panes = call("pane.list", json!({}))?;
    let panes = panes["panes"].as_array().cloned().unwrap_or_default();
    let id = |pane: &Value| pane["pane_id"].as_str().unwrap_or_default().to_string();
    let focused = panes.iter().filter(|p| p["focused"].as_bool() == Some(true)).map(id).collect();
    Ok((panes.iter().map(id).collect(), focused))
}

fn watch_once() -> Result<()> {
    let mut stream = connect(json!({
        "id": "subscribe",
        "method": "events.subscribe",
        "params": {"subscriptions": [{"type": "pane.focused"}]},
    }))?;
    let ack = read_json_line(&mut stream)?.unwrap_or(Value::Null);
    if let Some(error) = ack.get("error") {
        return recoverable(format!("events.subscribe: {error}"));
    }
    with_locked_history(true, |history| {
        for pane_id in pane_ids_and_focused()?.1 {
            history.visit(&pane_id);
        }
        Ok(())
    })?;
    while let Some(event) = read_json_line(&mut stream)? {
        if event.get("event").and_then(Value::as_str) == Some("pane_focused") {
            let Some(pane_id) = event.get("data").and_then(|d| d.get("pane_id")).and_then(Value::as_str) else {
                return Err(Failure::Fatal(format!("pane_focused event without data.pane_id: {event}")));
            };
            with_locked_history(false, |history| {
                history.visit(pane_id);
                Ok(())
            })?;
        }
    }
    recoverable("herdr closed the event stream")
}

fn watch() -> Result<()> {
    loop {
        match watch_once() {
            Err(Failure::Recoverable(message)) => eprintln!("{message}"),
            other => return other,
        }
        std::thread::sleep(Duration::from_secs(RECONNECT_SECONDS));
    }
}

fn local_timestamp() -> String {
    let seconds = SystemTime::now().duration_since(UNIX_EPOCH).expect("the clock is after 1970").as_secs() as libc::time_t;
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    let mut buffer = [0 as libc::c_char; 64];
    unsafe {
        libc::localtime_r(&seconds, &mut tm);
        libc::strftime(buffer.as_mut_ptr(), buffer.len(), c"%Y-%m-%dT%H:%M:%S%z".as_ptr(), &tm);
        CStr::from_ptr(buffer.as_ptr()).to_string_lossy().into_owned()
    }
}

fn log_move(direction: i64, before: i64, after: i64, target: Option<&str>) -> Result<()> {
    let log_file = home().join("Library/Logs/herdr-focus-history.log");
    fs::create_dir_all(log_file.parent().expect("the log file has a parent"))?;
    let name = if direction < 0 { "back" } else { "forward" };
    let outcome = target.map_or("no live pane".to_string(), |t| format!("target={t}"));
    let mut file = OpenOptions::new().append(true).create(true).open(log_file)?;
    writeln!(file, "{} {name} index {before}->{after} {outcome}", local_timestamp())?;
    Ok(())
}

fn move_focus(direction: i64) -> Result<()> {
    with_locked_history(false, |history| {
        let (alive, focused) = pane_ids_and_focused()?;
        let before = history.index;
        let target = history.step(direction, |pane| alive.iter().any(|a| a == pane));
        log_move(direction, before, history.index, target.as_deref())?;
        if let Some(target) = target {
            call("pane.focus", json!({"pane_id": target}))?;
            if !focused.contains(&target) {
                history.expect(&target);
            }
        }
        Ok(())
    })
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().collect();
    let result = match args.get(1).map(String::as_str) {
        Some("watch") if args.len() == 2 => watch(),
        Some("back") if args.len() == 2 => move_focus(-1),
        Some("forward") if args.len() == 2 => move_focus(1),
        _ => {
            eprintln!("{USAGE}");
            return ExitCode::from(1);
        }
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(Failure::Recoverable(message) | Failure::Fatal(message)) => {
            eprintln!("{message}");
            ExitCode::from(1)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;
    use std::rc::Rc;

    fn everything_alive(_: &str) -> bool {
        true
    }

    fn visited(panes: &[&str]) -> History {
        let mut history = History::new(Box::new(now));
        for pane in panes {
            history.visit(pane);
        }
        history
    }

    fn fake_clock(start: f64) -> (Rc<Cell<f64>>, Box<dyn Fn() -> f64>) {
        let time = Rc::new(Cell::new(start));
        let reader = Rc::clone(&time);
        (time, Box::new(move || reader.get()))
    }

    fn roundtrip(history: &History) -> History {
        History::from_json(&history.to_json(), Box::new(now)).ok().expect("state roundtrips")
    }

    #[test]
    fn back_and_forward_walk_the_visit_order() {
        let mut history = visited(&["a", "b", "c"]);
        assert_eq!(history.step(-1, everything_alive).as_deref(), Some("b"));
        assert_eq!(history.step(-1, everything_alive).as_deref(), Some("a"));
        assert_eq!(history.step(1, everything_alive).as_deref(), Some("b"));
    }

    #[test]
    fn stepping_past_either_end_returns_nothing_and_keeps_position() {
        let mut history = visited(&["a", "b"]);
        assert_eq!(history.step(1, everything_alive), None);
        history.step(-1, everything_alive);
        assert_eq!(history.step(-1, everything_alive), None);
        assert_eq!(history.index, 0);
    }

    #[test]
    fn focus_event_caused_by_stepping_is_not_pushed() {
        let mut history = visited(&["a", "b", "c"]);
        let target = history.step(-1, everything_alive).expect("b is alive");
        history.visit(&target);
        assert_eq!(history.stack, ["a", "b", "c"]);
        assert_eq!(history.step(1, everything_alive).as_deref(), Some("c"));
    }

    #[test]
    fn new_focus_after_back_drops_the_forward_entries() {
        let mut history = visited(&["a", "b", "c"]);
        history.step(-1, everything_alive);
        history.visit("d");
        assert_eq!(history.stack, ["a", "b", "d"]);
        assert_eq!(history.step(1, everything_alive), None);
    }

    #[test]
    fn refocusing_the_current_pane_is_not_pushed() {
        assert_eq!(visited(&["a", "a", "b", "b"]).stack, ["a", "b"]);
    }

    #[test]
    fn closed_panes_are_skipped() {
        let mut history = visited(&["a", "b", "c"]);
        assert_eq!(history.step(-1, |pane| pane != "b").as_deref(), Some("a"));
    }

    #[test]
    fn only_closed_panes_ahead_returns_nothing() {
        let mut history = visited(&["a", "b"]);
        assert_eq!(history.step(-1, |_| false), None);
        assert_eq!(history.index, 1);
    }

    #[test]
    fn oldest_entries_are_dropped_past_the_limit() {
        let names: Vec<String> = (0..STACK_LIMIT + 5).map(|i| i.to_string()).collect();
        let history = visited(&names.iter().map(String::as_str).collect::<Vec<_>>());
        assert_eq!(history.stack.len(), STACK_LIMIT);
        assert_eq!(history.stack[history.index as usize], (STACK_LIMIT + 4).to_string());
    }

    #[test]
    fn state_roundtrips_through_json_form() {
        let mut history = visited(&["a", "b", "c"]);
        history.step(-1, everything_alive);
        assert_eq!(roundtrip(&history).step(1, everything_alive).as_deref(), Some("c"));
    }

    #[test]
    fn expected_events_are_consumed_after_the_stack_moved_on() {
        let mut history = visited(&["a", "b", "c"]);
        let back = history.step(-1, everything_alive).expect("b is alive");
        history.expect(&back);
        let forward = history.step(1, everything_alive).expect("c is alive");
        history.expect(&forward);
        history.visit("b");
        history.visit("c");
        assert_eq!(history.stack, ["a", "b", "c"]);
        assert_eq!(history.index, 2);
        assert!(history.expected.is_empty());
    }

    #[test]
    fn expired_expectation_does_not_swallow_a_real_focus_change() {
        let (time, clock) = fake_clock(1000.0);
        let mut history = History { stack: vec!["a".into(), "b".into(), "c".into()], index: 2, expected: vec![], clock };
        let back = history.step(-1, everything_alive).expect("b is alive");
        history.expect(&back);
        time.set(time.get() + EXPECTED_EVENT_TTL_SECONDS + 1.0);
        history.visit("a");
        assert_eq!(history.stack, ["a", "b", "a"]);
    }

    #[test]
    fn expectation_left_by_a_move_to_the_focused_pane_expires_because_herdr_emits_no_event_for_it() {
        let (time, clock) = fake_clock(1000.0);
        let mut history = History { stack: vec!["a".into(), "b".into(), "c".into()], index: 2, expected: vec![], clock };
        history.expect("b");
        time.set(time.get() + EXPECTED_EVENT_TTL_SECONDS + 1.0);
        history.visit("b");
        assert_eq!(history.stack, ["a", "b", "c", "b"]);
    }

    #[test]
    fn expectation_survives_the_json_roundtrip() {
        let mut history = visited(&["a", "b"]);
        history.expect("a");
        let mut restored = roundtrip(&history);
        restored.visit("a");
        assert_eq!(restored.stack, ["a", "b"]);
    }
}
