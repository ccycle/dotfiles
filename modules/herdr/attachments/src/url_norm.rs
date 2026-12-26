use std::env;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use regex::Regex;

use crate::model::{ALLOWED_SCHEMES, Entry, Link, LinkKind};
use crate::store::{now_iso, realpath};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedUrl {
    pub url: String,
    pub norm_url: String,
    pub kind: LinkKind,
    pub link_ref: Option<String>,
}

fn expand_user(raw: &str) -> PathBuf {
    if raw == "~" {
        if let Ok(home) = env::var("HOME") {
            return PathBuf::from(home);
        }
    } else if let Some(rest) = raw.strip_prefix("~/")
        && let Ok(home) = env::var("HOME")
    {
        return PathBuf::from(home).join(rest);
    }
    PathBuf::from(raw)
}

pub fn path_to_file_uri(path: &Path) -> String {
    let bytes = path.as_os_str().as_encoded_bytes();
    let mut out = String::from("file://");
    for &b in bytes {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~' | b'/') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

pub fn file_uri_to_path(url: &str) -> Option<PathBuf> {
    let rest = url.strip_prefix("file://")?;
    let path_part = rest.strip_prefix("localhost").unwrap_or(rest);
    let path_part = path_part.split(['?', '#']).next().unwrap_or(path_part);
    let bytes = path_part.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let Ok(hex_str) = std::str::from_utf8(&bytes[i + 1..i + 3])
            && let Ok(val) = u8::from_str_radix(hex_str, 16)
        {
            decoded.push(val);
            i += 3;
            continue;
        }
        decoded.push(bytes[i]);
        i += 1;
    }
    let decoded_str = String::from_utf8(decoded).ok()?;
    Some(PathBuf::from(decoded_str))
}

fn rfc3986_split(raw: &str) -> Option<(String, String, String, String)> {
    static RE: OnceLock<Regex> = OnceLock::new();
    let re = RE.get_or_init(|| {
        Regex::new(r"^([A-Za-z][A-Za-z0-9+.-]*):(?://([^/?#]*))?([^?#]*)(?:\?([^#]*))?(?:#.*)?$")
            .expect("valid rfc3986 regex")
    });
    let caps = re.captures(raw)?;
    let scheme = caps.get(1).map(|m| m.as_str()).unwrap_or("").to_string();
    let netloc = caps.get(2).map(|m| m.as_str()).unwrap_or("").to_string();
    let path = caps.get(3).map(|m| m.as_str()).unwrap_or("").to_string();
    let query = caps.get(4).map(|m| m.as_str()).unwrap_or("").to_string();
    Some((scheme, netloc, path, query))
}

pub fn normalize_url(raw_url: &str, base_dir: Option<&str>) -> Result<ParsedUrl, String> {
    let mut raw = raw_url.trim().to_string();
    if raw.is_empty() || raw.chars().any(|c| matches!(c, '\n' | '\r' | '\t')) {
        return Err(format!("invalid URL: {raw_url:?}"));
    }
    if !raw.contains("://") {
        let mut candidate = expand_user(&raw);
        if !candidate.is_absolute()
            && let Some(base) = base_dir
        {
            candidate = Path::new(base).join(candidate);
        }
        if candidate.exists() {
            raw = path_to_file_uri(&realpath(&candidate));
        } else {
            return Err(format!("unsupported URL or missing file path: {raw_url}"));
        }
    }
    if raw.chars().any(char::is_whitespace) {
        return Err(format!("URL must not contain whitespace: {raw_url:?}"));
    }

    let (scheme_raw, netloc_raw, path_raw, mut query) =
        rfc3986_split(&raw).ok_or_else(|| format!("invalid URL: {raw_url:?}"))?;
    let scheme = scheme_raw.to_lowercase();
    if !ALLOWED_SCHEMES.contains(&scheme.as_str()) {
        return Err(format!("unsupported URL scheme '{scheme}': {raw_url}"));
    }

    let netloc = netloc_raw.to_lowercase();
    let mut path = path_raw.trim_end_matches('/').to_string();
    let mut link_ref: Option<String> = None;
    let mut inferred_kind = LinkKind::Ref;

    static PR_RE: OnceLock<Regex> = OnceLock::new();
    let pr_re = PR_RE.get_or_init(|| {
        Regex::new(r"^/([^/]+/[^/]+)/pulls?/([0-9]+)(?:/(?:files|commits|checks|timeline))?$")
            .expect("valid pr regex")
    });
    static ISSUE_RE: OnceLock<Regex> = OnceLock::new();
    let issue_re = ISSUE_RE.get_or_init(|| {
        Regex::new(r"^/([^/]+/[^/]+)/issues/([0-9]+)(?:/.*)?$").expect("valid issue regex")
    });
    static LINEAR_RE: OnceLock<Regex> = OnceLock::new();
    let linear_re = LINEAR_RE.get_or_init(|| {
        Regex::new(r"^/([^/]+)/issue/([A-Za-z][A-Za-z0-9]*-[0-9]+)(?:/[^/]*)?$")
            .expect("valid linear regex")
    });

    if netloc == "linear.app"
        && let Some(caps) = linear_re.captures(&path)
    {
        let r = caps[2].to_uppercase();
        path = format!("/{}/issue/{r}", &caps[1]);
        query.clear();
        link_ref = Some(r);
        inferred_kind = LinkKind::Issue;
    } else if let Some(caps) = pr_re.captures(&path) {
        let seg = if path.contains("/pulls/") {
            "/pulls/"
        } else {
            "/pull/"
        };
        let num = caps[2].to_string();
        let new_path = format!("/{}{seg}{num}", &caps[1]);
        path = new_path;
        query.clear();
        link_ref = Some(format!("PR#{num}"));
        inferred_kind = LinkKind::Pr;
    } else if let Some(caps) = issue_re.captures(&path) {
        let num = caps[2].to_string();
        let new_path = format!("/{}/issues/{num}", &caps[1]);
        path = new_path;
        query.clear();
        link_ref = Some(format!("Issue#{num}"));
        inferred_kind = LinkKind::Issue;
    } else if scheme == "obsidian" {
        inferred_kind = LinkKind::Note;
    } else if netloc.starts_with("reports.") || path.contains("/agent-reports/") {
        inferred_kind = LinkKind::Report;
    } else if scheme == "https"
        && netloc.ends_with(".internal")
        && netloc.matches('.').count() >= 3
    {
        inferred_kind = LinkKind::Preview;
    } else if scheme == "file" {
        inferred_kind = if path.to_lowercase().ends_with(".md") {
            LinkKind::Note
        } else {
            LinkKind::Doc
        };
    }

    let query_suffix = if query.is_empty() {
        String::new()
    } else {
        format!("?{query}")
    };
    let norm_url = if scheme == "http" || scheme == "https" {
        format!("{netloc}{path}{query_suffix}")
    } else {
        format!("{scheme}://{netloc}{path}{query_suffix}")
    };

    Ok(ParsedUrl {
        url: raw,
        norm_url,
        kind: inferred_kind,
        link_ref,
    })
}

pub fn upsert_link<'a>(
    entry: &'a mut Entry,
    parsed: &ParsedUrl,
    kind: Option<LinkKind>,
    title: Option<&str>,
    added_by: Option<&str>,
) -> (&'a mut Link, bool) {
    let final_kind = kind.unwrap_or(parsed.kind);
    if let Some(idx) = entry
        .links
        .iter()
        .position(|x| x.norm_url == parsed.norm_url)
    {
        let existing = &mut entry.links[idx];
        if parsed.url.len() <= existing.url.len() || !parsed.url.contains('#') {
            existing.url = parsed.url.clone();
        }
        if kind.is_some() {
            existing.kind = final_kind;
        }
        if let Some(ref r) = parsed.link_ref {
            existing.link_ref = Some(r.clone());
        }
        if let Some(t) = title
            && !t.is_empty()
        {
            existing.title = t.to_string();
        }
        return (&mut entry.links[idx], false);
    }
    let item = Link {
        url: parsed.url.clone(),
        norm_url: parsed.norm_url.clone(),
        link_ref: parsed.link_ref.clone(),
        kind: final_kind,
        title: title.unwrap_or("").to_string(),
        added_by: added_by.unwrap_or("agent").to_string(),
        added_at: now_iso(),
        pr_state: None,
        pr_status: None,
    };
    entry.links.push(item);
    let last = entry.links.len() - 1;
    (&mut entry.links[last], true)
}

fn link_matches(target: &str, norm_target: Option<&str>, item: &Link) -> bool {
    item.url == target || norm_target.is_some_and(|n| item.norm_url == n)
}

fn compute_norm_target(target: &str, base_dir: Option<&str>) -> Option<String> {
    if target.contains("://") {
        normalize_url(target, base_dir).ok().map(|p| p.norm_url)
    } else {
        None
    }
}

pub fn remove_link_from_entry(entry: &mut Entry, target: &str, base_dir: Option<&str>) -> usize {
    let trimmed = target.trim();
    let norm_target = compute_norm_target(trimmed, base_dir);
    let before = entry.links.len();
    entry
        .links
        .retain(|item| !link_matches(trimmed, norm_target.as_deref(), item));
    before - entry.links.len()
}

pub fn remove_links_from_entry(
    entry: &mut Entry,
    targets: &[String],
    base_dir: Option<&str>,
) -> usize {
    let matchers: Vec<(String, Option<String>)> = targets
        .iter()
        .map(|target| {
            let trimmed = target.trim();
            let norm = compute_norm_target(trimmed, base_dir);
            (trimmed.to_string(), norm)
        })
        .collect();
    let before = entry.links.len();
    entry.links.retain(|item| {
        !matchers
            .iter()
            .any(|(trimmed, norm)| link_matches(trimmed, norm.as_deref(), item))
    });
    before - entry.links.len()
}

pub fn edit_links_bulk(
    entry: &mut Entry,
    targets: &[String],
    kind: Option<LinkKind>,
    title: Option<&str>,
    base_dir: Option<&str>,
) -> Vec<usize> {
    let matchers: Vec<(String, Option<String>)> = targets
        .iter()
        .map(|target| {
            let trimmed = target.trim();
            let norm = compute_norm_target(trimmed, base_dir);
            (trimmed.to_string(), norm)
        })
        .collect();
    let mut updated = Vec::new();
    for (idx, item) in entry.links.iter_mut().enumerate() {
        if matchers
            .iter()
            .any(|(trimmed, norm)| link_matches(trimmed, norm.as_deref(), item))
        {
            if let Some(k) = kind {
                if k != LinkKind::Pr {
                    item.pr_state = None;
                    item.pr_status = None;
                }
                item.kind = k;
            }
            if let Some(t) = title {
                item.title = t.to_string();
            }
            updated.push(idx);
        }
    }
    updated
}

pub fn edit_link(
    entry: &mut Entry,
    old_url: &str,
    parsed: Option<&ParsedUrl>,
    kind: Option<LinkKind>,
    title: Option<&str>,
    base_dir: Option<&str>,
) -> Result<usize, String> {
    let trimmed = old_url.trim();
    let norm_target = compute_norm_target(trimmed, base_dir);
    let item_idx = entry
        .links
        .iter()
        .position(|x| link_matches(trimmed, norm_target.as_deref(), x))
        .ok_or_else(|| format!("link not found: {old_url}"))?;

    let merge_idx = parsed.and_then(|p| {
        entry
            .links
            .iter()
            .enumerate()
            .find(|&(i, x)| i != item_idx && x.norm_url == p.norm_url)
            .map(|(i, _)| i)
    });

    let target_idx = merge_idx.unwrap_or(item_idx);
    {
        let target = &mut entry.links[target_idx];
        if let Some(p) = parsed {
            if target.norm_url != p.norm_url {
                target.pr_state = None;
                target.pr_status = None;
            }
            target.url = p.url.clone();
            target.norm_url = p.norm_url.clone();
            target.link_ref = p.link_ref.clone();
        }
        if let Some(k) = kind {
            if k != LinkKind::Pr {
                target.pr_state = None;
                target.pr_status = None;
            }
            target.kind = k;
        }
        if let Some(t) = title {
            target.title = t.to_string();
        }
    }

    let final_idx = if merge_idx.is_some() {
        entry.links.remove(item_idx);
        if target_idx > item_idx {
            target_idx - 1
        } else {
            target_idx
        }
    } else {
        target_idx
    };

    Ok(final_idx)
}

pub fn move_link_in_entry(entry: &mut Entry, url: &str, direction: isize) -> bool {
    let Some(idx) = entry.links.iter().position(|item| item.url == url) else {
        return false;
    };
    let new_idx = idx as isize + direction;
    if new_idx < 0 || (new_idx as usize) >= entry.links.len() {
        return false;
    }
    entry.links.swap(idx, new_idx as usize);
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::PrState;
    use std::collections::BTreeMap;

    #[test]
    fn normalize_url_cases() {
        let pr = normalize_url(
            "https://forgejo.mac-mini-m4-pro.internal/ccycle/dotfiles/pulls/184/files#diff-1",
            None,
        )
        .unwrap();
        assert_eq!(pr.kind, LinkKind::Pr);
        assert_eq!(pr.link_ref.as_deref(), Some("PR#184"));
        assert_eq!(
            pr.norm_url,
            "forgejo.mac-mini-m4-pro.internal/ccycle/dotfiles/pulls/184"
        );

        let gh = normalize_url("https://github.com/org/repo/pull/42/commits?w=1", None).unwrap();
        assert_eq!(gh.kind, LinkKind::Pr);
        assert_eq!(gh.link_ref.as_deref(), Some("PR#42"));
        assert_eq!(gh.norm_url, "github.com/org/repo/pull/42");

        let issue =
            normalize_url("https://github.com/org/repo/issues/99#issuecomment-12", None).unwrap();
        assert_eq!(issue.kind, LinkKind::Issue);
        assert_eq!(issue.link_ref.as_deref(), Some("Issue#99"));
        assert_eq!(issue.norm_url, "github.com/org/repo/issues/99");

        let linear = normalize_url(
            "https://linear.app/acme/issue/abc-123/renamed#c",
            None,
        )
        .unwrap();
        assert_eq!(linear.kind, LinkKind::Issue);
        assert_eq!(linear.link_ref.as_deref(), Some("ABC-123"));
        assert_eq!(linear.norm_url, "linear.app/acme/issue/ABC-123");

        let rep = normalize_url(
            "https://reports.mac-mini-m4-pro.internal/agent-reports/dotfiles/a.html",
            None,
        )
        .unwrap();
        assert_eq!(rep.kind, LinkKind::Report);

        let prev = normalize_url("https://slug.grafana.mac-mini-m4-pro.internal", None).unwrap();
        assert_eq!(prev.kind, LinkKind::Preview);

        let obs = normalize_url("obsidian://open?vault=zettelkasten&file=test", None).unwrap();
        assert_eq!(obs.kind, LinkKind::Note);
        assert_eq!(obs.norm_url, "obsidian://open?vault=zettelkasten&file=test");

        let md = normalize_url("file:///tmp/design.md", None).unwrap();
        assert_eq!(md.kind, LinkKind::Note);
        assert_eq!(md.norm_url, "file:///tmp/design.md");

        assert!(normalize_url("javascript:alert(1)", None).is_err());
        assert!(normalize_url("https://example.com\nfoo", None).is_err());
    }

    #[test]
    fn file_uri_roundtrip_decodes_spaces_and_utf8() {
        let original = Path::new("/tmp/my notes/設計メモ.md");
        let uri = path_to_file_uri(original);
        assert!(uri.contains("%20"));
        assert_eq!(file_uri_to_path(&uri).as_deref(), Some(original));
    }

    #[test]
    fn edit_link_merges_duplicates_and_clears_stale_pr_state() {
        let mut entry = Entry {
            schema_version: 1,
            entry_key: "k".to_string(),
            repo_key: None,
            repo_name: None,
            branch: None,
            checkout_path: None,
            workspace_label: None,
            summary: String::new(),
            links: vec![],
            note_file: None,
            last_pr_sync_at: None,
            updated_at: String::new(),
            extra: BTreeMap::new(),
        };
        let pr = normalize_url("https://github.com/o/r/pull/1", None).unwrap();
        let issue = normalize_url("https://github.com/o/r/issues/2", None).unwrap();
        let (pr_item, _) = upsert_link(&mut entry, &pr, None, Some("PR one"), None);
        pr_item.pr_state = Some(PrState::Merged);
        upsert_link(&mut entry, &issue, None, Some("Issue two"), None);

        let moved = normalize_url("https://github.com/o/r/pull/3", None).unwrap();
        let idx = edit_link(
            &mut entry,
            &pr.url,
            Some(&moved),
            Some(LinkKind::Pr),
            Some("PR three"),
            None,
        )
        .unwrap();
        assert_eq!(entry.links[idx].url, "https://github.com/o/r/pull/3");
        assert_eq!(entry.links[idx].pr_state, None);
        assert_eq!(entry.links.len(), 2);

        let target = normalize_url("https://github.com/o/r/issues/2#top", None).unwrap();
        let merged_idx = edit_link(
            &mut entry,
            "https://github.com/o/r/pull/3",
            Some(&target),
            Some(LinkKind::Issue),
            Some("Merged"),
            None,
        )
        .unwrap();
        assert_eq!(entry.links[merged_idx].norm_url, "github.com/o/r/issues/2");
        assert_eq!(entry.links[merged_idx].title, "Merged");
        assert_eq!(entry.links.len(), 1);
    }

    #[test]
    fn bulk_edit_and_bulk_remove_links() {
        let mut entry = Entry {
            schema_version: 1,
            entry_key: "k".to_string(),
            repo_key: None,
            repo_name: None,
            branch: None,
            checkout_path: None,
            workspace_label: None,
            summary: String::new(),
            links: vec![],
            note_file: None,
            last_pr_sync_at: None,
            updated_at: String::new(),
            extra: BTreeMap::new(),
        };
        let pr = normalize_url("https://github.com/o/r/pull/1", None).unwrap();
        let issue = normalize_url("https://github.com/o/r/issues/2", None).unwrap();
        let doc = normalize_url("https://example.com/doc", None).unwrap();
        let (pr_item, _) = upsert_link(&mut entry, &pr, None, Some("PR one"), None);
        pr_item.pr_state = Some(PrState::Open);
        upsert_link(&mut entry, &issue, None, Some("Issue two"), None);
        upsert_link(&mut entry, &doc, Some(LinkKind::Doc), Some("Doc"), None);

        let targets = vec![pr.url.clone(), issue.url.clone()];
        let updated = edit_links_bulk(
            &mut entry,
            &targets,
            Some(LinkKind::Report),
            Some("Shared"),
            None,
        );
        assert_eq!(updated, vec![0, 1]);
        assert_eq!(entry.links[0].kind, LinkKind::Report);
        assert_eq!(entry.links[0].pr_state, None);
        assert_eq!(entry.links[0].title, "Shared");
        assert_eq!(entry.links[1].kind, LinkKind::Report);
        assert_eq!(entry.links[1].title, "Shared");
        assert_eq!(entry.links[2].kind, LinkKind::Doc);
        assert_eq!(entry.links[2].title, "Doc");

        let removed = remove_links_from_entry(&mut entry, &targets, None);
        assert_eq!(removed, 2);
        assert_eq!(entry.links.len(), 1);
        assert_eq!(entry.links[0].url, doc.url);
    }
}
