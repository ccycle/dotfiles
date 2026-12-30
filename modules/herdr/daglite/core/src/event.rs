use clap::ValueEnum;
use serde::{Deserialize, Serialize};

macro_rules! words {
    ($name:ident { $($variant:ident),+ }) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ValueEnum)]
        #[serde(rename_all = "snake_case")]
        pub enum $name { $($variant),+ }
    };
}

words!(By {
    Human,
    Agent,
    Ingest
});
words!(Cause {
    New,
    SentBack,
    Followup
});
words!(HypothesisStatus {
    Open,
    Supported,
    Refuted,
    Inconclusive
});
words!(Tier {
    Verified,
    Reported,
    Heuristic,
    Asserted
});
words!(AgentStatus {
    Idle,
    Working,
    Blocked,
    Done,
    Unknown
});
words!(PrState {
    Open,
    Merged,
    Closed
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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ValueEnum)]
pub enum Verdict {
    #[serde(rename = "VERIFIED")]
    Verified,
    #[serde(rename = "NOT VERIFIED")]
    NotVerified,
    #[serde(rename = "INCONCLUSIVE")]
    Inconclusive,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Criterion {
    pub text: String,
    pub check: Option<String>,
    #[serde(default)]
    pub human: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, clap::Args)]
pub struct Links {
    #[arg(long, help = "Repository git common dir")]
    pub repo: Option<String>,
    #[arg(long)]
    pub branch: Option<String>,
    #[arg(long, help = "Pull request URL")]
    pub pr: Option<String>,
    #[arg(long, help = "Workspace id")]
    pub workspace: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Target {
    Hypothesis(String),
    Criterion(String),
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
        "shorten the title and put details in the description or the completion criteria",
    )
}

pub fn parse_description(description: &str) -> Result<String, String> {
    limited(
        "description",
        description,
        MAX_DESCRIPTION_CHARS,
        "shorten the description and put details in sub-issues or the completion criteria",
    )
}

pub fn parse_date(date: &str) -> Result<String, String> {
    chrono::NaiveDate::parse_from_str(date, "%Y-%m-%d")
        .map(|_| date.into())
        .map_err(|e| format!("{date}: expected an ISO date YYYY-MM-DD ({e})"))
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AgentRef {
    pub harness: String,
    pub model: Option<String>,
    pub session: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Requester {
    Human,
    Agent(AgentRef),
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct IssueFields {
    pub title: Option<String>,
    pub description: Option<String>,
    pub parent: Option<String>,
    pub blocked_by: Option<Vec<String>>,
    pub assignee: Option<AgentRef>,
    pub worktree_path: Option<String>,
    pub priority: Option<Priority>,
    pub due_date: Option<String>,
    pub links: Links,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "body", rename_all = "snake_case")]
pub enum Body {
    IssueCreated {
        requested_by: Requester,
        completion_criteria: Vec<Criterion>,
        fields: IssueFields,
    },
    IssueEdited {
        issue: String,
        fields: IssueFields,
    },
    IssueStarted {
        issue: String,
    },
    IssueClosed {
        issue: String,
    },
    HypothesisStated {
        attempt: String,
        statement: String,
    },
    HypothesisUpdated {
        hypothesis: String,
        status: HypothesisStatus,
    },
    VerificationRecorded {
        target: Target,
        method: String,
        evidence: String,
        tier: Tier,
        verdict: Verdict,
        reason: Option<String>,
    },
    AskOpened {
        issue: String,
        ask: String,
    },
    AskAnswered {
        ask: String,
        answer: String,
    },
    Acked {
        issue: String,
    },
    AgentStatusObserved {
        issue: String,
        pane: String,
        agent: Option<String>,
        status: AgentStatus,
    },
    PrObserved {
        issue: String,
        state: PrState,
    },
    WorktreeObserved {
        issue: String,
        present: bool,
    },
    Nudged {
        attempt: String,
    },
    SessionAttached {
        issue: String,
        agent: AgentRef,
    },
    IssueApproved {
        issue: String,
        note: Option<String>,
    },
    CoordinatorNotified {
        event_id: String,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Event {
    pub id: String,
    pub ts: String,
    pub by: By,
    pub body: Body,
}
