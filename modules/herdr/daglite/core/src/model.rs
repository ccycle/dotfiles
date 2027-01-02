use std::collections::BTreeMap;

use chrono::NaiveDate;
use clap::ValueEnum;
use serde::{Deserialize, Serialize};

macro_rules! word_enum {
    ($name:ident { $($variant:ident),+ $(,)? }) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ValueEnum)]
        #[serde(rename_all = "snake_case")]
        pub enum $name { $($variant),+ }
    };
}

word_enum!(Actor {
    Human,
    Agent,
    Observer,
});

word_enum!(RunnerStatus {
    Idle,
    Working,
    Blocked,
    Done,
    Unknown,
});

word_enum!(PullRequestStatus {
    Open,
    Merged,
    Closed,
});

word_enum!(CheckOutcome {
    Passed,
    Failed,
    Inconclusive,
});

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, ValueEnum)]
#[serde(rename_all = "snake_case")]
pub enum Priority {
    P0,
    P1,
    #[default]
    P2,
    P3,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum CheckGate {
    Command { command: String },
    Human,
    Agent,
}

impl CheckGate {
    pub fn gate_type_str(&self) -> &'static str {
        match self {
            CheckGate::Command { .. } => "command",
            CheckGate::Human => "human",
            CheckGate::Agent => "agent",
        }
    }

    pub fn command(&self) -> Option<&str> {
        match self {
            CheckGate::Command { command } => Some(command.as_str()),
            CheckGate::Human | CheckGate::Agent => None,
        }
    }

    pub fn from_parts(gate_type: &str, command: Option<String>) -> Result<Self, String> {
        match gate_type {
            "command" => Ok(CheckGate::Command {
                command: command.ok_or("command gate requires a command")?,
            }),
            "human" => Ok(CheckGate::Human),
            "agent" => Ok(CheckGate::Agent),
            other => Err(format!("unknown check gate type: {other}")),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HumanWaitReason {
    UnansweredQuestion,
    PendingApproval,
    AgentBlocked,
    InconclusiveCheck,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum IssueStatus {
    Blocked { by: Vec<String> },
    Ready,
    InProgress,
    NeedsHuman { reason: HumanWaitReason },
    InReview,
    Deferred,
    Completed,
    Stale,
}

impl IssueStatus {
    pub fn name(&self) -> &'static str {
        match self {
            IssueStatus::Blocked { .. } => "blocked",
            IssueStatus::Ready => "ready",
            IssueStatus::InProgress => "in_progress",
            IssueStatus::NeedsHuman { .. } => "needs_human",
            IssueStatus::InReview => "in_review",
            IssueStatus::Deferred => "deferred",
            IssueStatus::Completed => "completed",
            IssueStatus::Stale => "stale",
        }
    }

    pub fn is_needs_human(&self) -> bool {
        matches!(self, IssueStatus::NeedsHuman { .. })
    }

    pub fn wait_reason(&self) -> Option<HumanWaitReason> {
        match self {
            IssueStatus::NeedsHuman { reason } => Some(*reason),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Session {
    pub harness: String,
    pub model: Option<String>,
    pub session_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Requester {
    Human,
    Agent(Session),
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, clap::Args)]
pub struct ExternalLinks {
    #[arg(long, help = "Repository git common dir")]
    pub repository: Option<String>,
    #[arg(long)]
    pub branch: Option<String>,
    #[arg(long, help = "Pull request URL")]
    pub pull_request: Option<String>,
    #[arg(long, help = "Workspace identifier (e.g. herdr workspace id)")]
    pub workspace: Option<String>,
    #[arg(
        long,
        help = "Review artifact URL or file path; repeat for several. Added to the issue's artifacts"
    )]
    pub artifact: Vec<String>,
}

pub const MAX_TITLE_CHARS: usize = 64;
pub const MAX_DESCRIPTION_CHARS: usize = 1024;

fn limited(what: &str, text: &str, limit: usize, hint: &str) -> Result<String, String> {
    let length = text.chars().count();
    if length > limit {
        return Err(format!(
            "{what} is {length} characters, the limit is {limit}; {hint}"
        ));
    }
    Ok(text.into())
}

pub fn parse_title(title: &str) -> Result<String, String> {
    limited(
        "title",
        title,
        MAX_TITLE_CHARS,
        "shorten the title and put details in the description or acceptance checks",
    )
}

pub fn parse_description(description: &str) -> Result<String, String> {
    limited(
        "description",
        description,
        MAX_DESCRIPTION_CHARS,
        "shorten the description and put details in sub-issues or acceptance checks",
    )
}

pub fn parse_date(date: &str) -> Result<String, String> {
    NaiveDate::parse_from_str(date, "%Y-%m-%d")
        .map(|_| date.into())
        .map_err(|e| format!("{date}: expected an ISO date YYYY-MM-DD ({e})"))
}

pub fn word(value: impl Serialize) -> String {
    match serde_json::to_value(value) {
        Ok(serde_json::Value::String(w)) => w.to_lowercase().replace(' ', "_"),
        other => unreachable!("not a word enum: {other:?}"),
    }
}

pub fn parse_word<T: for<'de> Deserialize<'de>>(text: &str) -> Result<T, String> {
    serde_json::from_value(serde_json::Value::String(text.into()))
        .map_err(|e| format!("invalid value {text:?}: {e}"))
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CheckInput {
    pub description: String,
    pub gate: CheckGate,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Check {
    pub id: String,
    pub description: String,
    pub gate: CheckGate,
    pub outcome: Option<CheckOutcome>,
    pub note: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RunnerState {
    pub status: RunnerStatus,
    pub run_seq: i64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct IssuePatch {
    pub title: Option<String>,
    pub description: Option<String>,
    pub parent_id: Option<String>,
    pub blocked_by: Option<Vec<String>>,
    pub worktree_path: Option<String>,
    pub priority: Option<Priority>,
    pub due_date: Option<String>,
    pub links: ExternalLinks,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Issue {
    pub id: String,
    pub title: String,
    pub description: Option<String>,
    pub requested_by: Requester,
    pub parent_id: Option<String>,
    pub blocked_by: Vec<String>,
    pub priority: Priority,
    pub due_date: Option<String>,
    pub checks: Vec<Check>,
    pub sessions: Vec<Session>,
    pub worktree_path: Option<String>,
    pub links: ExternalLinks,
    pub pull_request_status: Option<PullRequestStatus>,
    pub worktree_present: Option<bool>,
    pub runners: BTreeMap<String, RunnerState>,
    pub deferred: bool,
    pub started: bool,
    pub closed: bool,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Question {
    pub id: String,
    pub issue_id: String,
    pub prompt: String,
    pub answer: Option<String>,
    pub asked_at: String,
    pub answered_at: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EventRecord {
    pub seq: i64,
    pub id: String,
    pub issue_id: Option<String>,
    pub actor: Actor,
    pub kind: String,
    pub payload: serde_json::Value,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct TreeNode {
    pub id: String,
    pub parent: Option<String>,
    pub depth: usize,
    pub label: String,
    pub refs: Vec<String>,
    pub attrs: Vec<String>,
}

#[derive(Debug, Default, Serialize)]
pub struct Snapshot {
    pub issues: BTreeMap<String, Issue>,
    pub questions: BTreeMap<String, Question>,
}

fn tree_node(
    id: &str,
    parent: Option<&str>,
    depth: usize,
    label: String,
    attrs: Vec<String>,
) -> TreeNode {
    TreeNode {
        id: id.into(),
        parent: parent.map(Into::into),
        depth,
        label,
        refs: vec![],
        attrs,
    }
}

impl Snapshot {
    pub fn agent_pane<'a>(&'a self, id: &'a str) -> Option<&'a str> {
        self.root(id)
            .runners
            .iter()
            .find(|(_, r)| r.status != RunnerStatus::Unknown)
            .map(|(slot, _)| slot.as_str())
    }

    fn root<'a>(&'a self, id: &'a str) -> &'a Issue {
        let issue = &self.issues[id];
        issue
            .parent_id
            .as_deref()
            .and_then(|p| self.issues.contains_key(p).then_some(p))
            .map_or(issue, |p| self.root(p))
    }

    pub fn issue_for(
        &self,
        repository: Option<&str>,
        branch: Option<&str>,
        workspace: Option<&str>,
    ) -> Option<&str> {
        let linked = |links: &ExternalLinks| match &links.branch {
            Some(linked) => {
                branch == Some(linked.as_str())
                    && links
                        .repository
                        .as_deref()
                        .is_none_or(|r| repository == Some(r))
            }
            None => links.workspace.is_some() && links.workspace.as_deref() == workspace,
        };
        self.issues
            .iter()
            .rev()
            .find(|(_, issue)| linked(&issue.links))
            .map(|(id, _)| id.as_str())
    }

    pub fn status_of(&self, id: &str) -> IssueStatus {
        let issue = &self.issues[id];
        let has_runner = |s: RunnerStatus| issue.runners.values().any(|r| r.status == s);
        let all_checks_passed = issue
            .checks
            .iter()
            .all(|c| c.outcome == Some(CheckOutcome::Passed));
        let pull_request_landed = match (&issue.links.pull_request, issue.pull_request_status) {
            (None, None) => true,
            (_, st) => st == Some(PullRequestStatus::Merged),
        };
        if issue.closed || (issue.parent_id.is_none() && all_checks_passed && pull_request_landed) {
            return IssueStatus::Completed;
        }
        if issue.deferred {
            return IssueStatus::Deferred;
        }
        let has_unanswered_question = self
            .questions
            .values()
            .any(|q| q.issue_id == id && q.answer.is_none());
        if has_unanswered_question {
            return IssueStatus::NeedsHuman {
                reason: HumanWaitReason::UnansweredQuestion,
            };
        }
        if has_runner(RunnerStatus::Blocked) {
            return IssueStatus::NeedsHuman {
                reason: HumanWaitReason::AgentBlocked,
            };
        }
        if issue
            .checks
            .iter()
            .any(|c| c.outcome == Some(CheckOutcome::Inconclusive))
        {
            return IssueStatus::NeedsHuman {
                reason: HumanWaitReason::InconclusiveCheck,
            };
        }
        let pending_approval = !has_runner(RunnerStatus::Working)
            && issue
                .checks
                .iter()
                .any(|c| matches!(c.gate, CheckGate::Human) && c.outcome != Some(CheckOutcome::Passed))
            && issue
                .checks
                .iter()
                .filter(|c| !matches!(c.gate, CheckGate::Human))
                .all(|c| c.outcome == Some(CheckOutcome::Passed));
        if pending_approval {
            return IssueStatus::NeedsHuman {
                reason: HumanWaitReason::PendingApproval,
            };
        }
        if issue.pull_request_status == Some(PullRequestStatus::Open) {
            return IssueStatus::InReview;
        }
        let root = self.root(id);
        let lost = root.worktree_present == Some(false)
            && root.runners.values().all(|r| r.status == RunnerStatus::Unknown);
        if lost {
            return IssueStatus::Stale;
        }
        if has_runner(RunnerStatus::Working) || issue.started {
            return IssueStatus::InProgress;
        }
        let unresolved_blockers: Vec<String> = issue
            .blocked_by
            .iter()
            .filter(|b| {
                self.issues.contains_key(b.as_str())
                    && self.status_of(b) != IssueStatus::Completed
            })
            .cloned()
            .collect();
        if !unresolved_blockers.is_empty() {
            return IssueStatus::Blocked {
                by: unresolved_blockers,
            };
        }
        if issue.parent_id.is_some() || issue.sessions.is_empty() {
            IssueStatus::Ready
        } else {
            IssueStatus::InProgress
        }
    }

    pub fn ready_issues(&self) -> Vec<&str> {
        let mut ready: Vec<(&str, Priority)> = self
            .issues
            .iter()
            .filter(|(id, _)| self.status_of(id) == IssueStatus::Ready)
            .map(|(id, issue)| (id.as_str(), issue.priority))
            .collect();
        ready.sort_by_key(|(_, p)| *p as u8);
        ready.into_iter().map(|(id, _)| id).collect()
    }

    pub fn unverified_agent_checks(
        &self,
        issue_id: &str,
        slot_id: &str,
    ) -> Option<(String, Vec<&Check>)> {
        let issue = self.issues.get(issue_id)?;
        let runner = issue.runners.get(slot_id)?;
        if !matches!(runner.status, RunnerStatus::Idle | RunnerStatus::Done)
            || runner.run_seq <= 0
        {
            return None;
        }
        let pending: Vec<&Check> = issue
            .checks
            .iter()
            .filter(|c| !matches!(c.gate, CheckGate::Human) && c.outcome.is_none())
            .collect();
        (!pending.is_empty())
            .then_some((format!("{issue_id}:{slot_id}:{}", runner.run_seq), pending))
    }

    pub fn children(&self, issue_id: &str) -> Vec<&str> {
        self.issues
            .iter()
            .filter(|(_, c)| c.parent_id.as_deref() == Some(issue_id))
            .map(|(id, _)| id.as_str())
            .collect()
    }

    pub fn progress(&self, issue_id: &str) -> Option<(usize, usize)> {
        let children = self.children(issue_id);
        let completed = children
            .iter()
            .filter(|c| self.status_of(c) == IssueStatus::Completed)
            .count();
        (!children.is_empty()).then_some((completed, children.len()))
    }

    pub fn nodes(&self, today: NaiveDate) -> Vec<TreeNode> {
        let mut nodes = Vec::new();
        for (id, _) in self.issues.iter().filter(|(_, i)| i.parent_id.is_none()) {
            self.issue_nodes(id, 0, today, &mut nodes);
        }
        nodes
    }

    fn issue_nodes(&self, issue_id: &str, depth: usize, today: NaiveDate, nodes: &mut Vec<TreeNode>) {
        let issue = &self.issues[issue_id];
        let status = self.status_of(issue_id);
        let children = self.children(issue_id);
        let mut label = issue.title.clone();
        if let Some((done, total)) = self.progress(issue_id) {
            label.push_str(&format!("  progress:{done}/{total}"));
        }
        let overdue = status != IssueStatus::Completed
            && issue
                .due_date
                .as_deref()
                .and_then(|d| NaiveDate::parse_from_str(d, "%Y-%m-%d").ok())
                .is_some_and(|due| due < today);
        let mut attrs = vec![
            "type:issue".into(),
            format!("status:{}", status.name()),
            format!(
                "pull_request:{}",
                issue.pull_request_status.map_or("none".into(), word)
            ),
            format!("priority:{}", word(issue.priority)),
        ];
        if let Some(reason) = status.wait_reason() {
            attrs.push(format!("wait_reason:{}", word(reason)));
        }
        if overdue {
            attrs.push("overdue".into());
        }
        let mut line = tree_node(issue_id, issue.parent_id.as_deref(), depth, label, attrs);
        line.refs = issue
            .blocked_by
            .iter()
            .filter_map(|b| self.issues.get(b).map(|i| i.title.clone()))
            .collect();
        nodes.push(line);

        let child_depth = depth + 1;
        for (id, q) in self.questions.iter().filter(|(_, q)| q.issue_id == issue_id) {
            let state = if q.answer.is_some() { "answered" } else { "open" };
            let label = match &q.answer {
                Some(ans) => format!("{} -> {ans}", q.prompt),
                None => q.prompt.clone(),
            };
            nodes.push(tree_node(
                id,
                Some(issue_id),
                child_depth,
                label,
                vec!["type:question".into(), state.into()],
            ));
        }
        for check in &issue.checks {
            let outcome = check.outcome.map_or("pending".into(), word);
            let attrs = vec![
                "type:check".into(),
                format!("gate:{}", check.gate.gate_type_str()),
                format!("outcome:{outcome}"),
            ];
            let label = match &check.note {
                Some(note) => format!("{} ({note})", check.description),
                None => check.description.clone(),
            };
            nodes.push(tree_node(
                &check.id,
                Some(issue_id),
                child_depth,
                label,
                attrs,
            ));
        }
        for child in children {
            self.issue_nodes(child, child_depth, today, nodes);
        }
    }
}
