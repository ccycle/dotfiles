use crate::{Error, Result};
use std::collections::HashMap;
use std::fs;

pub fn join(base: &str, parts: &[&str]) -> String {
    let mut path = base.to_string();
    for part in parts {
        if part.starts_with('/') {
            path = part.to_string();
        } else if path.is_empty() || path.ends_with('/') {
            path.push_str(part);
        } else {
            path.push('/');
            path.push_str(part);
        }
    }
    path
}

pub fn join2(base: &str, part: &str) -> String {
    join(base, &[part])
}

pub fn split(path: &str) -> (String, String) {
    let i = path.rfind('/').map_or(0, |i| i + 1);
    let (mut head, tail) = (path[..i].to_string(), path[i..].to_string());
    if !head.is_empty() && head.chars().any(|c| c != '/') {
        head = head.trim_end_matches('/').to_string();
    }
    (head, tail)
}

pub fn dirname(path: &str) -> String {
    split(path).0
}

pub fn basename(path: &str) -> &str {
    path.rfind('/').map_or(path, |i| &path[i + 1..])
}

pub fn normpath(path: &str) -> String {
    if path.is_empty() {
        return ".".to_string();
    }
    let initial_slashes = if path.starts_with("//") && !path.starts_with("///") {
        2
    } else if path.starts_with('/') {
        1
    } else {
        0
    };
    let mut comps: Vec<&str> = Vec::new();
    for comp in path.split('/') {
        if comp.is_empty() || comp == "." {
            continue;
        }
        if comp != ".." || (initial_slashes == 0 && comps.is_empty()) || comps.last() == Some(&"..") {
            comps.push(comp);
        } else if !comps.is_empty() {
            comps.pop();
        }
    }
    let joined = format!("{}{}", "/".repeat(initial_slashes), comps.join("/"));
    if joined.is_empty() { ".".to_string() } else { joined }
}

pub fn getcwd() -> Result<String> {
    std::env::current_dir().map(|p| p.to_string_lossy().into_owned()).map_err(Error::os)
}

pub fn abspath(path: &str) -> Result<String> {
    if path.starts_with('/') {
        Ok(normpath(path))
    } else {
        Ok(normpath(&join2(&getcwd()?, path)))
    }
}

pub fn realpath(path: &str) -> Result<String> {
    let (joined, _) = join_realpath("", path, &mut HashMap::new());
    abspath(&joined)
}

fn join_realpath(path: &str, rest: &str, seen: &mut HashMap<String, Option<String>>) -> (String, bool) {
    let mut path = path.to_string();
    let mut rest = rest;
    if rest.starts_with('/') {
        rest = &rest[1..];
        path = "/".to_string();
    }
    while !rest.is_empty() {
        let (name, tail) = rest.split_once('/').unwrap_or((rest, ""));
        rest = tail;
        if name.is_empty() || name == "." {
            continue;
        }
        if name == ".." {
            if path.is_empty() {
                path = "..".to_string();
            } else {
                let (head, last) = split(&path);
                path = if last == ".." { join(&head, &["..", ".."]) } else { head };
            }
            continue;
        }
        let newpath = join2(&path, name);
        let is_link = fs::symlink_metadata(&newpath).map(|m| m.file_type().is_symlink()).unwrap_or(false);
        if !is_link {
            path = newpath;
            continue;
        }
        if let Some(known) = seen.get(&newpath) {
            match known {
                Some(resolved) => {
                    path = resolved.clone();
                    continue;
                }
                None => return (join2(&newpath, rest), false),
            }
        }
        seen.insert(newpath.clone(), None);
        let target = fs::read_link(&newpath).map(|t| t.to_string_lossy().into_owned()).unwrap_or_default();
        let (resolved, ok) = join_realpath(&path, &target, seen);
        if !ok {
            return (join2(&resolved, rest), false);
        }
        seen.insert(newpath, Some(resolved.clone()));
        path = resolved;
    }
    (path, true)
}

pub fn relpath(path: &str, start: &str) -> Result<String> {
    let start_abs = abspath(start)?;
    let path_abs = abspath(path)?;
    let start_list: Vec<&str> = start_abs.split('/').filter(|x| !x.is_empty()).collect();
    let path_list: Vec<&str> = path_abs.split('/').filter(|x| !x.is_empty()).collect();
    let common = start_list.iter().zip(&path_list).take_while(|(a, b)| a == b).count();
    let mut rel: Vec<&str> = vec![".."; start_list.len() - common];
    rel.extend(&path_list[common..]);
    if rel.is_empty() {
        return Ok(".".to_string());
    }
    Ok(join(rel[0], &rel[1..]))
}

pub fn home() -> Result<String> {
    std::env::var("HOME").map_err(|_| Error::key("HOME"))
}

pub fn expanduser(path: &str) -> Result<String> {
    if !path.starts_with('~') {
        return Ok(path.to_string());
    }
    let i = path[1..].find('/').map_or(path.len(), |i| i + 1);
    if i != 1 {
        return Ok(path.to_string());
    }
    let expanded = format!("{}{}", home()?.trim_end_matches('/'), &path[i..]);
    Ok(if expanded.is_empty() { "/".to_string() } else { expanded })
}

pub fn isdir(path: &str) -> bool {
    fs::metadata(path).map(|m| m.is_dir()).unwrap_or(false)
}

pub fn isfile(path: &str) -> bool {
    fs::metadata(path).map(|m| m.is_file()).unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normpath_matches_python() {
        assert_eq!(normpath("/a/./b/../c/"), "/a/c");
        assert_eq!(normpath("//a"), "//a");
        assert_eq!(normpath("///a"), "/a");
        assert_eq!(normpath("../x/.."), "..");
        assert_eq!(normpath("/.."), "/");
        assert_eq!(normpath(""), ".");
    }

    #[test]
    fn split_matches_python() {
        assert_eq!(split("/a/b/"), ("/a/b".into(), "".into()));
        assert_eq!(split("//x"), ("//".into(), "x".into()));
        assert_eq!(split("x"), ("".into(), "x".into()));
    }

    #[test]
    fn join_and_relpath_match_python() {
        assert_eq!(join("/a", &["b", "/c", "d"]), "/c/d");
        assert_eq!(relpath("/a/b/c", "/a/x").unwrap(), "../b/c");
        assert_eq!(relpath("/a", "/a").unwrap(), ".");
    }

    #[test]
    fn realpath_keeps_missing_tail() {
        assert_eq!(realpath("/nonexistent-xyz/a/../b").unwrap(), "/nonexistent-xyz/b");
    }
}
