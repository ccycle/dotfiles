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
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, clap::Args)]
pub struct Links {
    #[arg(long, help = "Repository git common dir (herdr repo_key)")]
    pub repo: Option<String>,
    #[arg(long)]
    pub branch: Option<String>,
    #[arg(long, help = "Pull request URL")]
    pub pr: Option<String>,
    #[arg(long, help = "Herdr workspace id")]
    pub workspace: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Target {
    Hypothesis(String),
    Criterion(String),
}

pub const MAX_TITLE_CHARS: usize = 64;

pub fn parse_title(title: &str) -> Result<String, String> {
    let length = title.chars().count();
    if length > MAX_TITLE_CHARS {
        return Err(format!(
            "title is {length} characters, the limit is {MAX_TITLE_CHARS}; shorten the title and put details in the prompt body or the completion criteria"
        ));
    }
    Ok(title.into())
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "body", rename_all = "snake_case")]
pub enum Body {
    TaskCreated {
        title: String,
        deps: Vec<String>,
        done_when: Vec<Criterion>,
        links: Links,
    },
    TaskLinked {
        task: String,
        links: Links,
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
        task: String,
        ask: String,
    },
    AskAnswered {
        ask: String,
        answer: String,
    },
    Acked {
        task: String,
    },
    AgentStatusObserved {
        task: String,
        pane: String,
        agent: Option<String>,
        status: AgentStatus,
    },
    PrObserved {
        task: String,
        state: PrState,
    },
    WorktreeObserved {
        task: String,
        present: bool,
    },
    Nudged {
        attempt: String,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub struct Event {
    pub id: String,
    pub ts: String,
    pub by: By,
    pub body: Body,
}
