use claude_hooks::hook::{exit_on_error, print_decision, read_payload};
use claude_hooks::json::{get, get_str};
use claude_hooks::path::{abspath, dirname, expanduser, isdir, join2, normpath, realpath};
use claude_hooks::process::Run;
use claude_hooks::text::splitlines;
use claude_hooks::{Error, Result};
use std::process::ExitCode;

const DEPLOYED_SKILL_DIRS: [&str; 3] = [".claude/skills", ".agents/skills", ".gemini/config/skills"];

fn edit_tool_path_key(tool: &str) -> Option<&'static str> {
    match tool {
        "Edit" | "Write" => Some("file_path"),
        "NotebookEdit" => Some("notebook_path"),
        _ => None,
    }
}

fn checkout(path: &str) -> Result<Option<(String, bool)>> {
    let probe = Run::new(&[
        "git",
        "-C",
        path,
        "rev-parse",
        "--path-format=absolute",
        "--show-toplevel",
        "--absolute-git-dir",
        "--git-common-dir",
    ])
    .output()?;
    if probe.code != 0 {
        return Ok(None);
    }
    let [toplevel, git_dir, common_dir] = splitlines(&probe.stdout)[..] else {
        return Err(Error::value("expected the toplevel, the git dir and the common dir"));
    };
    Ok(Some((realpath(toplevel)?, realpath(git_dir)? == realpath(common_dir)?)))
}

fn main_worktree_root(path: &str) -> Result<Option<String>> {
    Ok(checkout(path)?.filter(|(_, is_main)| *is_main).map(|(toplevel, _)| toplevel))
}

fn nearest_existing_dir(path: &str) -> Result<String> {
    let mut path = dirname(&abspath(path)?);
    while !isdir(&path) {
        path = dirname(&path);
    }
    Ok(path)
}

fn is_deployed_skill_path(path: &str) -> Result<bool> {
    for dir in DEPLOYED_SKILL_DIRS {
        if path.starts_with(&expanduser(&format!("~/{dir}/"))?) {
            return Ok(true);
        }
    }
    Ok(false)
}

fn run() -> Result<ExitCode> {
    let payload = read_payload()?;
    let Some(path_key) = edit_tool_path_key(get_str(&payload, "tool_name")?) else {
        return Ok(ExitCode::SUCCESS);
    };
    let cwd = get_str(&payload, "cwd")?;
    let target = normpath(&join2(cwd, get_str(get(&payload, "tool_input")?, path_key)?));
    let Some((root, is_main)) = checkout(cwd)? else {
        return Ok(ExitCode::SUCCESS);
    };
    if !is_main && is_deployed_skill_path(&target)? && isdir(&join2(&root, "modules/agents/skills")) {
        print_decision(
            "deny",
            &format!(
                "{target} is a deployed skill path outside this worktree: it resolves into the main checkout \
                 or creates a stray directory. Write the worktree copy instead: {root}/modules/agents/skills/<name>/... \
                 (global skill) or {root}/.agents/skills/<name>/... (repo-scoped skill)."
            ),
        );
        return Ok(ExitCode::SUCCESS);
    }
    if !is_main || std::env::var("HERDR_ENV").as_deref() != Ok("1") {
        return Ok(ExitCode::SUCCESS);
    }
    if main_worktree_root(&nearest_existing_dir(&target)?)?.as_deref() != Some(root.as_str()) {
        return Ok(ExitCode::SUCCESS);
    }
    print_decision(
        "deny",
        "This session runs in the main checkout, which stays a dispatcher inside Herdr: \
         it must not edit files there. Hand the implementation to a herdr worktree with \
         the /herdr-worktree skill, or continue from a herdr worktree session.",
    );
    Ok(ExitCode::SUCCESS)
}

fn main() -> ExitCode {
    exit_on_error(run())
}
