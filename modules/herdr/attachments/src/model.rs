use std::collections::BTreeMap;
use std::fmt;
use std::str::FromStr;

use clap::ValueEnum;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::store::resolve_note_path;

pub const SCHEMA_VERSION: u32 = 1;
pub const ALLOWED_SCHEMES: &[&str] = &["http", "https", "herdr", "obsidian", "file"];
pub const BADGE_TOKENS: &[&str] = &[
    "links_ref",
    "pr_attention",
    "pr_comments",
    "pr_waiting",
    "pr_ready",
    "pr_merged",
    "pr_inactive",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, ValueEnum)]
#[serde(rename_all = "lowercase")]
pub enum LinkKind {
    Pr,
    Issue,
    Report,
    Preview,
    Note,
    Doc,
    #[default]
    Ref,
}

impl LinkKind {
    pub const ALL: &[Self] = &[
        Self::Pr,
        Self::Issue,
        Self::Report,
        Self::Preview,
        Self::Note,
        Self::Doc,
        Self::Ref,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Pr => "pr",
            Self::Issue => "issue",
            Self::Report => "report",
            Self::Preview => "preview",
            Self::Note => "note",
            Self::Doc => "doc",
            Self::Ref => "ref",
        }
    }

    pub fn all_names_joined(sep: &str) -> String {
        Self::ALL
            .iter()
            .map(|k| k.as_str())
            .collect::<Vec<_>>()
            .join(sep)
    }
}

impl fmt::Display for LinkKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for LinkKind {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "pr" => Ok(Self::Pr),
            "issue" => Ok(Self::Issue),
            "report" => Ok(Self::Report),
            "preview" => Ok(Self::Preview),
            "note" => Ok(Self::Note),
            "doc" => Ok(Self::Doc),
            "ref" => Ok(Self::Ref),
            _ => Err(format!(
                "invalid kind '{s}'; expected one of {}",
                Self::all_names_joined(", ")
            )),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PrState {
    Draft,
    Open,
    Merged,
    Closed,
}

impl PrState {
    pub fn is_terminal(self) -> bool {
        matches!(self, Self::Merged | Self::Closed)
    }
}

impl FromStr for PrState {
    type Err = ();

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "draft" => Ok(Self::Draft),
            "open" => Ok(Self::Open),
            "merged" => Ok(Self::Merged),
            "closed" => Ok(Self::Closed),
            _ => Err(()),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Review {
    Approved,
    ChangesRequested,
    Pending,
    NotRequired,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Mergeability {
    Mergeable,
    Conflicts,
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Ci {
    Passing,
    Failing,
    Running,
    NoChecks,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct PrStatus {
    pub review: Review,
    pub mergeability: Mergeability,
    pub ci: Ci,
    pub awaiting_reply: bool,
}

impl PrStatus {
    pub fn labels(&self) -> Vec<&'static str> {
        let mut out = vec![match self.review {
            Review::Approved => "approved",
            Review::ChangesRequested => "changes requested",
            Review::Pending => "review pending",
            Review::NotRequired => "no review required",
        }];
        out.push(match self.ci {
            Ci::Passing => "CI passing",
            Ci::Failing => "CI failing",
            Ci::Running => "CI running",
            Ci::NoChecks => "no CI",
        });
        match self.mergeability {
            Mergeability::Mergeable => out.push("mergeable"),
            Mergeability::Conflicts => out.push("conflicts"),
            Mergeability::Unknown => {}
        }
        if self.awaiting_reply {
            out.push("new comments");
        }
        out
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Tone {
    Attention,
    Comments,
    Waiting,
    Ready,
    Merged,
    Inactive,
}

impl Tone {
    pub fn token_and_hex(self) -> (&'static str, &'static str) {
        match self {
            Self::Attention => ("pr_attention", "#f85149"),
            Self::Comments => ("pr_comments", "#39c5cf"),
            Self::Waiting => ("pr_waiting", "#d29922"),
            Self::Ready => ("pr_ready", "#3fb950"),
            Self::Merged => ("pr_merged", "#a371f7"),
            Self::Inactive => ("pr_inactive", "#8b949e"),
        }
    }

    pub fn ansi(self) -> String {
        let hex = &self.token_and_hex().1[1..];
        let c = |i: usize| u8::from_str_radix(&hex[i..i + 2], 16).expect("valid hex color");
        format!("\x1b[38;2;{};{};{}m", c(0), c(2), c(4))
    }
}

pub fn pr_headline(
    state: Option<PrState>,
    status: Option<&PrStatus>,
) -> Option<(&'static str, Tone)> {
    use Tone::*;
    let state = state?;
    let fallback = match state {
        PrState::Merged => return Some(("merged", Merged)),
        PrState::Closed => return Some(("closed", Inactive)),
        PrState::Draft => ("draft", Waiting),
        PrState::Open => ("open", Inactive),
    };
    let Some(s) = status else {
        return Some(fallback);
    };
    Some(if s.review == Review::ChangesRequested {
        ("changes requested", Attention)
    } else if s.awaiting_reply {
        ("new comments", Comments)
    } else if s.mergeability == Mergeability::Conflicts {
        ("conflicts", Attention)
    } else if s.ci == Ci::Failing {
        ("CI failing", Attention)
    } else if s.ci == Ci::Running {
        ("CI running", Waiting)
    } else if state == PrState::Draft {
        ("draft", Waiting)
    } else if s.review == Review::Pending {
        ("review pending", Waiting)
    } else if s.mergeability == Mergeability::Mergeable {
        ("mergeable", Ready)
    } else {
        fallback
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LiveStatus {
    Open,
    ClosedWorktree,
    ClosedWorkspace,
    Removed,
}

impl LiveStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Open => "open",
            Self::ClosedWorktree => "closed_worktree",
            Self::ClosedWorkspace => "closed_workspace",
            Self::Removed => "removed",
        }
    }

    pub fn sort_order(self) -> u8 {
        match self {
            Self::Open => 0,
            Self::ClosedWorktree => 1,
            Self::ClosedWorkspace => 2,
            Self::Removed => 3,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, ValueEnum)]
#[serde(rename_all = "lowercase")]
pub enum PickerMode {
    #[default]
    Current,
    All,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum ToggleField {
    Mode,
    Archived,
}

fn default_schema_version() -> u32 {
    SCHEMA_VERSION
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Link {
    pub url: String,
    #[serde(default)]
    pub norm_url: String,
    #[serde(rename = "ref", default)]
    pub link_ref: Option<String>,
    #[serde(default)]
    pub kind: LinkKind,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub added_by: String,
    #[serde(default)]
    pub added_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pr_state: Option<PrState>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pr_status: Option<PrStatus>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Entry {
    #[serde(default = "default_schema_version")]
    pub schema_version: u32,
    pub entry_key: String,
    #[serde(default)]
    pub repo_key: Option<String>,
    #[serde(default)]
    pub repo_name: Option<String>,
    #[serde(default)]
    pub branch: Option<String>,
    #[serde(default)]
    pub checkout_path: Option<String>,
    #[serde(default)]
    pub workspace_label: Option<String>,
    #[serde(default)]
    pub summary: String,
    #[serde(default)]
    pub links: Vec<Link>,
    #[serde(default)]
    pub note_file: Option<String>,
    #[serde(default)]
    pub last_pr_sync_at: Option<i64>,
    #[serde(default)]
    pub updated_at: String,
    #[serde(flatten)]
    pub extra: BTreeMap<String, Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EnrichedEntry {
    #[serde(flatten)]
    pub entry: Entry,
    pub live_status: LiveStatus,
    pub agent_status: String,
    pub workspace_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TargetContext {
    pub entry_key: String,
    pub is_git: bool,
    pub repo_key: Option<String>,
    pub repo_name: Option<String>,
    pub branch: Option<String>,
    pub checkout_path: Option<String>,
    pub workspace_id: Option<String>,
    pub workspace_label: Option<String>,
    pub tokens: Option<BTreeMap<String, String>>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct WorkspaceWorktree {
    #[serde(default)]
    pub checkout_path: Option<String>,
    #[serde(default)]
    pub repo_key: Option<String>,
    #[serde(default)]
    pub repo_name: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct LiveWorkspace {
    #[serde(default)]
    pub workspace_id: Option<String>,
    #[serde(default)]
    pub label: Option<String>,
    #[serde(default)]
    pub agent_status: Option<String>,
    #[serde(default)]
    pub focused: bool,
    #[serde(default)]
    pub worktree: Option<WorkspaceWorktree>,
    #[serde(default)]
    pub tokens: Option<BTreeMap<String, String>>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct LiveAgent {
    #[serde(default)]
    pub workspace_id: Option<String>,
    #[serde(default)]
    pub pane_id: Option<String>,
    #[serde(default)]
    pub cwd: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct PickerState {
    #[serde(default)]
    pub mode: PickerMode,
    #[serde(default)]
    pub archived: bool,
    #[serde(default)]
    pub current_key: Option<String>,
    #[serde(default)]
    pub current_ws: Option<String>,
    #[serde(default)]
    pub current_ctx: Option<TargetContext>,
}

pub fn primary_pr_link(entry: &Entry) -> Option<&Link> {
    let prs = || {
        entry.links.iter().filter(|item| {
            item.kind == LinkKind::Pr && item.link_ref.as_deref().is_some_and(|r| !r.is_empty())
        })
    };
    prs()
        .filter(|l| l.pr_state.is_some_and(|s| !s.is_terminal()))
        .min_by_key(|l| pr_headline(l.pr_state, l.pr_status.as_ref()).map(|(_, tone)| tone))
        .or_else(|| prs().next())
}

pub fn compute_badge(entry: &Entry) -> Option<String> {
    if !entry.links.is_empty() {
        let primary = primary_pr_link(entry)
            .or_else(|| {
                entry.links.iter().find(|item| {
                    item.kind == LinkKind::Issue
                        && item.link_ref.as_deref().is_some_and(|r| !r.is_empty())
                })
            })
            .or_else(|| {
                entry
                    .links
                    .iter()
                    .find(|item| item.link_ref.as_deref().is_some_and(|r| !r.is_empty()))
            });
        if let Some(primary) = primary {
            let link_ref = primary.link_ref.as_deref().unwrap_or("");
            if entry.links.len() > 1 {
                return Some(format!("{link_ref} +{}", entry.links.len() - 1));
            }
            return Some(link_ref.to_string());
        }
        return if entry.links.len() == 1 {
            Some("1 link".to_string())
        } else {
            Some(format!("{} links", entry.links.len()))
        };
    }
    let note_exists = resolve_note_path(entry)
        .and_then(|p| p.metadata().ok())
        .is_some_and(|m| m.len() > 0);
    if !entry.summary.is_empty() || note_exists {
        return Some("note".to_string());
    }
    None
}

pub fn badge_tokens(entry: &Entry) -> BTreeMap<String, String> {
    let mut map = BTreeMap::new();
    let Some(badge) = compute_badge(entry) else {
        return map;
    };
    let key = primary_pr_link(entry)
        .and_then(|l| pr_headline(l.pr_state, l.pr_status.as_ref()))
        .map_or("links_ref", |(_, tone)| tone.token_and_hex().0);
    map.insert(key.to_string(), badge);
    map
}

#[cfg(test)]
mod tests {
    use super::*;

    fn empty_entry() -> Entry {
        Entry {
            schema_version: SCHEMA_VERSION,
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
        }
    }

    fn link(url: &str, kind: LinkKind, link_ref: Option<&str>, pr_state: Option<PrState>) -> Link {
        Link {
            url: url.to_string(),
            norm_url: url.to_string(),
            link_ref: link_ref.map(str::to_string),
            kind,
            title: String::new(),
            added_by: "agent".to_string(),
            added_at: String::new(),
            pr_state,
            pr_status: None,
        }
    }

    #[test]
    fn compute_badge_priorities() {
        let mut entry = empty_entry();
        assert_eq!(compute_badge(&entry), None);
        entry.summary = "work".to_string();
        assert_eq!(compute_badge(&entry).as_deref(), Some("note"));

        entry
            .links
            .push(link("https://example.com", LinkKind::Ref, None, None));
        assert_eq!(compute_badge(&entry).as_deref(), Some("1 link"));

        entry.links.push(link(
            "https://linear.app/a/issue/ABC-1",
            LinkKind::Issue,
            Some("ABC-1"),
            None,
        ));
        assert_eq!(compute_badge(&entry).as_deref(), Some("ABC-1 +1"));

        entry.links.push(link(
            "https://github.com/o/r/pull/9",
            LinkKind::Pr,
            Some("PR#9"),
            Some(PrState::Open),
        ));
        assert_eq!(compute_badge(&entry).as_deref(), Some("PR#9 +2"));
        assert_eq!(
            badge_tokens(&entry).get("pr_inactive").map(String::as_str),
            Some("PR#9 +2")
        );
    }

    fn pr(n: u32, state: PrState) -> Link {
        link(
            &format!("https://github.com/o/r/pull/{n}"),
            LinkKind::Pr,
            Some(&format!("PR#{n}")),
            Some(state),
        )
    }

    #[test]
    fn badge_prefers_open_pr_over_terminal() {
        let mut entry = empty_entry();
        entry.links = vec![pr(1, PrState::Merged), pr(2, PrState::Open)];
        assert_eq!(compute_badge(&entry).as_deref(), Some("PR#2 +1"));
        assert_eq!(
            badge_tokens(&entry),
            BTreeMap::from([("pr_inactive".to_string(), "PR#2 +1".to_string())])
        );

        entry.links = vec![pr(1, PrState::Closed), pr(2, PrState::Merged)];
        assert_eq!(compute_badge(&entry).as_deref(), Some("PR#1 +1"));
    }

    #[test]
    fn badge_prefers_open_pr_needing_action() {
        let mut entry = empty_entry();
        let mut ready = pr(1, PrState::Open);
        ready.pr_status = Some(status(
            Review::Approved,
            Mergeability::Mergeable,
            Ci::Passing,
            false,
        ));
        let mut failing = pr(2, PrState::Open);
        failing.pr_status = Some(status(
            Review::Approved,
            Mergeability::Mergeable,
            Ci::Failing,
            false,
        ));
        entry.links = vec![ready, failing];
        assert_eq!(compute_badge(&entry).as_deref(), Some("PR#2 +1"));
        assert!(badge_tokens(&entry).contains_key("pr_attention"));

        entry.links = vec![pr(3, PrState::Open), pr(4, PrState::Open)];
        assert_eq!(compute_badge(&entry).as_deref(), Some("PR#3 +1"));
    }

    fn status(
        review: Review,
        mergeability: Mergeability,
        ci: Ci,
        awaiting_reply: bool,
    ) -> PrStatus {
        PrStatus {
            review,
            mergeability,
            ci,
            awaiting_reply,
        }
    }

    #[test]
    fn badge_tokens_follow_tones() {
        use Tone::*;
        let all = [Attention, Comments, Waiting, Ready, Merged, Inactive];
        let tokens: Vec<&str> = all.iter().map(|t| t.token_and_hex().0).collect();
        assert_eq!(&BADGE_TOKENS[1..], tokens.as_slice());
        assert_eq!(Tone::Attention.ansi(), "\x1b[38;2;248;81;73m");
    }

    #[test]
    fn pr_headline_priorities() {
        use Ci::*;
        use Mergeability::*;
        use Review::*;
        let open = Some(PrState::Open);
        let label = |state, status: Option<&PrStatus>| pr_headline(state, status).map(|h| h.0);
        assert_eq!(label(None, None), None);
        assert_eq!(label(open, None), Some("open"));
        assert_eq!(label(Some(PrState::Draft), None), Some("draft"));
        assert_eq!(label(Some(PrState::Merged), None), Some("merged"));
        assert_eq!(label(Some(PrState::Closed), None), Some("closed"));
        let cases = [
            (open, status(ChangesRequested, Conflicts, Failing, true), "changes requested"),
            (open, status(Approved, Conflicts, Failing, true), "new comments"),
            (open, status(Approved, Conflicts, Failing, false), "conflicts"),
            (open, status(Approved, Mergeable, Failing, false), "CI failing"),
            (open, status(Approved, Mergeable, Running, false), "CI running"),
            (Some(PrState::Draft), status(NotRequired, Unknown, Passing, false), "draft"),
            (open, status(Pending, Mergeable, Passing, false), "review pending"),
            (open, status(Approved, Mergeable, Passing, false), "mergeable"),
            (open, status(NotRequired, Unknown, NoChecks, false), "open"),
        ];
        for (state, st, want) in cases {
            assert_eq!(label(state, Some(&st)), Some(want), "{st:?}");
        }
    }
}
