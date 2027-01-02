use claude_hooks::hook::{exit_on_error, print_decision, read_payload};
use claude_hooks::json::{get, get_str};
use claude_hooks::path::{home, isfile, join, join2, realpath, relpath, split};
use claude_hooks::pr_command::matches;
use claude_hooks::{Result, shlex};
use fancy_regex::Regex;
use std::process::ExitCode;

struct Guard {
    single_plain_rm: Regex,
    glob: Regex,
    inside_tmp: Regex,
    herdr_worktrees: String,
}

impl Guard {
    fn new() -> Result<Guard> {
        let option = r"(?:-[rRfvd]+|--recursive|--force|--verbose)";
        let literal = r"[A-Za-z0-9_./,:@%+=*?-]";
        let target = format!(r#"(?:/{literal}*|[A-Za-z0-9_]{literal}*|'/(?:{literal}| )*'|"/(?:{literal}| )*")"#);
        Ok(Guard {
            single_plain_rm: Regex::new(&format!(r"^(?:rm(?: +{option})*(?: +--)?((?: +{target})+) *)$")).unwrap(),
            glob: Regex::new(r"[*?]").unwrap(),
            inside_tmp: Regex::new(&format!(
                r"^(?:(?:{}|/private/var/folders/[^/]+/[^/]+/T)/.+)$",
                fancy_regex::escape(&realpath("/tmp")?)
            ))
            .unwrap(),
            herdr_worktrees: realpath(&join(&home()?, &[".herdr", "worktrees"]))?,
        })
    }

    fn real_removal_root(&self, target: &str, cwd: &str) -> Result<Option<String>> {
        if target.split('/').any(|part| part == "." || part == "..") {
            return Ok(None);
        }
        let (parent, name) = split(&join2(cwd, target));
        if matches(&self.glob, &parent) || name.contains("**") {
            return Ok(None);
        }
        let real_parent = realpath(&parent)?;
        let removes_children_or_follows_symlink = name.is_empty() || matches(&self.glob, &name);
        Ok(Some(if removes_children_or_follows_symlink { real_parent } else { join2(&real_parent, &name) }))
    }

    fn herdr_worktree_of(&self, cwd: &str) -> Result<Option<String>> {
        let rel = relpath(&realpath(cwd)?, &self.herdr_worktrees)?;
        let rel: Vec<&str> = rel.split('/').collect();
        if rel[0] == ".." || rel[0] == "." || rel.len() < 2 {
            return Ok(None);
        }
        let root = join(&self.herdr_worktrees, &[rel[0], rel[1]]);
        Ok(isfile(&join2(&root, ".git")).then_some(root))
    }

    fn strictly_inside_tmp(&self, target: &str, cwd: &str) -> Result<bool> {
        let removed = self.real_removal_root(target, cwd)?;
        Ok(target.starts_with('/') && removed.is_some_and(|r| matches(&self.inside_tmp, &r)))
    }

    fn strictly_inside_worktree(&self, target: &str, cwd: &str) -> Result<bool> {
        let root = self.herdr_worktree_of(cwd)?;
        let removed = self.real_removal_root(target, cwd)?;
        let (Some(root), Some(removed)) = (root, removed) else {
            return Ok(false);
        };
        let Some(inside) = removed.strip_prefix(&format!("{root}/")) else {
            return Ok(false);
        };
        Ok(!inside.split('/').any(|part| part == ".git"))
    }

    fn removes_only_disposable(&self, command: &str, cwd: &str) -> Result<bool> {
        let Some(plain) = self.single_plain_rm.captures(command).ok().flatten() else {
            return Ok(false);
        };
        for target in shlex::split(&plain[1])? {
            if !(self.strictly_inside_tmp(&target, cwd)? || self.strictly_inside_worktree(&target, cwd)?) {
                return Ok(false);
            }
        }
        Ok(true)
    }
}

fn run() -> Result<ExitCode> {
    let guard = Guard::new()?;
    let payload = read_payload()?;
    if get_str(&payload, "tool_name")? != "Bash" {
        return Ok(ExitCode::SUCCESS);
    }
    let command = get_str(get(&payload, "tool_input")?, "command")?;
    if guard.removes_only_disposable(command, get_str(&payload, "cwd")?)? {
        print_decision(
            "allow",
            "every rm target is a literal path strictly inside a temporary directory or the current herdr worktree (outside .git)",
        );
    }
    Ok(ExitCode::SUCCESS)
}

fn main() -> ExitCode {
    exit_on_error(run())
}
