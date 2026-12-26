use regex::Regex;

pub const STATUS_LABELS: [&str; 5] = ["Goal", "Done", "Result", "Next", "Waiting on"];
pub const MAX_HISTORY_LINES: usize = 5;

pub const TEMPLATE: &str =
    "Goal: <what the work is for; states the purpose even though set-summary names it too>
Done: <what has been done, or \"nothing yet\">
Result: <outcome so far or final result, or \"none yet\">
Next: <what is about to be done, or \"nothing\">
Waiting on: <person, event, or \"nothing\">

<YYYY-MM-DD>: <decision or milestone, newest first, at most 5 lines>";

pub fn template_help() -> String {
    format!(
        "Each status line is one short sentence. `note <text>` replaces the whole note: read it with `show` first, \
carry over what still matters, move lines in another shape into the history, and drop the oldest history line when full.\n\n{TEMPLATE}"
    )
}

pub fn validate(body: &str) -> Result<(), String> {
    check(body).map_err(|rule| {
        format!(
            "note rejected: {rule}\n\nExpected format:\n{}",
            template_help()
        )
    })
}

fn check(body: &str) -> Result<(), String> {
    let lines: Vec<&str> = body.lines().collect();
    for (i, label) in STATUS_LABELS.iter().enumerate() {
        let line = lines.get(i).ok_or_else(|| {
            format!(
                "line {} must start with `{label}: `, but the note ends after {} lines",
                i + 1,
                lines.len()
            )
        })?;
        let value = line
            .strip_prefix(label)
            .and_then(|rest| rest.strip_prefix(": "))
            .ok_or_else(|| format!("line {} must start with `{label}: `, found `{line}`", i + 1))?;
        if value.trim().is_empty() {
            return Err(format!("line {} (`{label}`) must not be empty", i + 1));
        }
    }
    let rest = &lines[STATUS_LABELS.len()..];
    let Some((blank, history)) = rest.split_first() else {
        return Ok(());
    };
    if !blank.trim().is_empty() {
        return Err(format!(
            "line {} must be blank (history follows the {} status lines after one blank line), found `{blank}`",
            STATUS_LABELS.len() + 1,
            STATUS_LABELS.len()
        ));
    }
    if history.len() > MAX_HISTORY_LINES {
        return Err(format!(
            "at most {MAX_HISTORY_LINES} history lines are allowed, found {}; drop the oldest",
            history.len()
        ));
    }
    let dated = Regex::new(r"^\d{4}-\d{2}-\d{2}: \S").expect("static regex");
    for (i, line) in history.iter().enumerate() {
        if !dated.is_match(line) {
            return Err(format!(
                "line {} must be a history line `YYYY-MM-DD: <text>`, found `{line}`",
                STATUS_LABELS.len() + 2 + i
            ));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const STATUS: &str = "Goal: g\nDone: d\nResult: r\nNext: n\nWaiting on: nothing";

    fn rejected(body: &str) -> String {
        let err = validate(body).expect_err("note should be rejected");
        assert!(
            err.contains(TEMPLATE),
            "error must carry the template: {err}"
        );
        err
    }

    #[test]
    fn accepts_status_lines_alone_and_with_history() {
        validate(STATUS).unwrap();
        validate(&format!("{STATUS}\n")).unwrap();
        validate(&format!("{STATUS}\n\n2026-12-26: a\n2026-12-25: b")).unwrap();
    }

    #[test]
    fn rejects_old_three_line_shape() {
        let err = rejected("Now: x\nNext: y\nWaiting on: nothing");
        assert!(err.contains("line 1 must start with `Goal: `"), "{err}");
    }

    #[test]
    fn rejects_missing_label() {
        let err = rejected("Goal: g\nDone: d\nNext: n\nWaiting on: nothing");
        assert!(err.contains("line 3 must start with `Result: `"), "{err}");
    }

    #[test]
    fn rejects_empty_value() {
        let err = rejected("Goal: g\nDone: \nResult: r\nNext: n\nWaiting on: w");
        assert!(err.contains("`Done`) must not be empty"), "{err}");
    }

    #[test]
    fn rejects_six_history_lines() {
        let history = (1..=6)
            .map(|d| format!("2026-12-0{d}: x"))
            .collect::<Vec<_>>()
            .join("\n");
        let err = rejected(&format!("{STATUS}\n\n{history}"));
        assert!(err.contains("at most 5 history lines"), "{err}");
    }

    #[test]
    fn rejects_undated_history_and_missing_blank_line() {
        assert!(rejected(&format!("{STATUS}\n\nfree text")).contains("YYYY-MM-DD"));
        assert!(rejected(&format!("{STATUS}\n2026-12-26: x")).contains("must be blank"));
    }
}
