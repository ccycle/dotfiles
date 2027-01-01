use std::path::PathBuf;

use clap::{ArgGroup, Subcommand};

use crate::model::*;
use crate::query;
use crate::store::{Store, database_path};

#[derive(Subcommand)]
pub enum Command {
    #[command(subcommand)]
    Issue(IssueCommand),
    #[command(subcommand)]
    Session(SessionCommand),
    #[command(group(ArgGroup::new("target").required(true).args(["hypothesis", "check"])))]
    Verify {
        #[arg(long)]
        hypothesis: Option<String>,
        #[arg(long, help = "<issue-id>#<n>")]
        check: Option<String>,
        #[arg(
            long,
            help = "Execute the check's declared command and record the outcome automatically"
        )]
        run: bool,
        #[arg(long, help = "Command or method that was run")]
        method: Option<String>,
        #[arg(long, help = "Commit, pull request, file:line, or output path")]
        evidence: Option<String>,
        #[arg(long)]
        tier: Option<EvidenceTier>,
        #[arg(long)]
        outcome: Option<CheckOutcome>,
        #[arg(long)]
        reason: Option<String>,
    },
    #[command(subcommand)]
    Question(QuestionCommand),
    #[command(subcommand)]
    Hypothesis(HypothesisCommand),
    #[command(subcommand)]
    Observe(ObserveCommand),
    #[command(about = "List ready issues ordered by priority")]
    Ready {
        #[arg(long)]
        json: bool,
    },
    #[command(about = "List recent events for pull-based consumers")]
    Events {
        #[arg(long, help = "Return only events strictly after this event id")]
        since: Option<String>,
        #[arg(long)]
        json: bool,
    },
    #[command(about = "Show the nodes matching a query, under their ancestors")]
    Query {
        #[arg(help = "key:value terms ANDed, -term, a | b, (groups), @saved (e.g. @human)")]
        query: String,
        #[arg(long)]
        json: bool,
    },
    #[command(about = "Print the current database snapshot as JSON")]
    Snapshot,
}

#[derive(Subcommand)]
pub enum SessionCommand {
    #[command(about = "Attach an agent session (harness + optional model/session id) to an issue")]
    Attach {
        #[arg(long)]
        issue: String,
        #[arg(long)]
        harness: String,
        #[arg(long)]
        model: Option<String>,
        #[arg(long)]
        session_id: Option<String>,
    },
}

#[derive(clap::Args)]
pub struct IssueArgs {
    #[arg(long, value_parser = parse_description)]
    description: Option<String>,
    #[arg(long, help = "Parent issue id: makes this a sub-issue")]
    parent: Option<String>,
    #[arg(long)]
    blocked_by: Vec<String>,
    #[arg(long, help = "Worktree checkout; stored as its canonical real path")]
    worktree_path: Option<PathBuf>,
    #[arg(long)]
    priority: Option<Priority>,
    #[arg(long, value_parser = parse_date, help = "YYYY-MM-DD")]
    due_date: Option<String>,
    #[command(flatten)]
    links: ExternalLinks,
}

impl IssueArgs {
    fn patch(self, title: Option<String>) -> Result<IssuePatch, String> {
        let worktree_path = self
            .worktree_path
            .map(|p| {
                std::fs::canonicalize(&p)
                    .map(|real| real.to_string_lossy().into_owned())
                    .map_err(|e| format!("--worktree-path {}: {e}", p.display()))
            })
            .transpose()?;
        Ok(IssuePatch {
            title,
            description: self.description,
            parent_id: self.parent,
            blocked_by: (!self.blocked_by.is_empty()).then_some(self.blocked_by),
            worktree_path,
            priority: self.priority,
            due_date: self.due_date,
            links: self.links,
        })
    }
}

#[derive(Subcommand)]
pub enum IssueCommand {
    #[command(about = "Create an issue; prints its id")]
    Add {
        #[arg(long, value_parser = parse_title)]
        title: String,
        #[arg(long, help = "Acceptance check; a sub-issue may have none")]
        check: Vec<String>,
        #[arg(
            long,
            help = "Explicit human-gated acceptance check (promotes issue to needs_human once other checks pass)"
        )]
        human_check: Vec<String>,
        #[arg(
            long,
            value_name = "N=COMMAND",
            help = "Shell command for the Nth --check"
        )]
        command: Vec<String>,
        #[command(flatten)]
        fields: Box<IssueArgs>,
    },
    #[command(about = "Update the given fields of an issue; others keep their values")]
    Edit {
        issue: String,
        #[arg(long, value_parser = parse_title)]
        title: Option<String>,
        #[command(flatten)]
        fields: Box<IssueArgs>,
    },
    #[command(about = "Mark an issue as in progress")]
    Start { issue: String },
    #[command(about = "Mark an issue as completed")]
    Close { issue: String },
    #[command(about = "Defer an issue until resumed or a new agent attempt starts")]
    Defer { issue: String },
    #[command(about = "Resume a deferred issue")]
    Resume { issue: String },
    #[command(about = "Human-approve an issue (passes human checks and answers open questions)")]
    Approve {
        issue: String,
        #[arg(long)]
        note: Option<String>,
    },
    #[command(about = "Validate title and description length without writing to the database")]
    Validate {
        #[arg(long, value_parser = parse_title)]
        title: Option<String>,
        #[arg(long, value_parser = parse_description)]
        description: Option<String>,
    },
}

#[derive(Subcommand)]
pub enum HypothesisCommand {
    Add {
        statement: String,
        #[arg(long)]
        attempt: String,
    },
    Set {
        hypothesis: String,
        status: HypothesisStatus,
    },
}

#[derive(Subcommand)]
pub enum QuestionCommand {
    #[command(about = "Ask the human a question about an issue; prints the question id")]
    Ask {
        #[arg(long)]
        issue: String,
        prompt: String,
    },
    #[command(about = "Record an answer to an open question")]
    Answer {
        question: String,
        #[arg(long)]
        actor: Actor,
        #[arg(long)]
        answer: String,
    },
}

#[derive(Subcommand)]
pub enum ObserveCommand {
    Runner {
        #[arg(long)]
        issue: String,
        #[arg(long)]
        slot: String,
        #[arg(long)]
        agent: Option<String>,
        status: RunnerStatus,
    },
    PullRequest {
        #[arg(long)]
        issue: String,
        status: PullRequestStatus,
    },
    Worktree {
        #[arg(long)]
        issue: String,
        #[arg(action = clap::ArgAction::Set)]
        present: bool,
    },
}

fn build_checks(
    descriptions: Vec<String>,
    human_descriptions: Vec<String>,
    commands: Vec<String>,
) -> Result<Vec<CheckInput>, String> {
    let mut checks: Vec<CheckInput> = descriptions
        .into_iter()
        .map(|description| CheckInput {
            description,
            gate: CheckGate::Agent,
        })
        .collect();
    for entry in commands {
        let (n, command) = entry
            .split_once('=')
            .ok_or_else(|| format!("--command {entry}: expected N=COMMAND"))?;
        let target = n
            .parse::<usize>()
            .ok()
            .and_then(|n| n.checked_sub(1))
            .and_then(|i| checks.get_mut(i))
            .ok_or_else(|| format!("--command {entry}: no --check number {n}"))?;
        target.gate = CheckGate::Command {
            command: command.into(),
        };
    }
    checks.extend(human_descriptions.into_iter().map(|description| CheckInput {
        description,
        gate: CheckGate::Human,
    }));
    Ok(checks)
}

pub fn today() -> chrono::NaiveDate {
    chrono::Local::now().date_naive()
}

pub fn run(
    command: Command,
    requester: &dyn Fn() -> Result<Requester, String>,
) -> Result<(), String> {
    if let Command::Issue(IssueCommand::Validate { .. }) = command {
        return Ok(());
    }
    let mut store = Store::open(&database_path()?)?;
    let json = |value: serde_json::Result<String>| value.map_err(|e| e.to_string());
    let resolve_actor = || -> Result<(Actor, Requester), String> {
        let req = requester()?;
        let actor = match req {
            Requester::Human => Actor::Human,
            Requester::Agent(_) => Actor::Agent,
        };
        Ok((actor, req))
    };

    match command {
        Command::Issue(IssueCommand::Validate { .. }) => unreachable!(),
        Command::Issue(IssueCommand::Add {
            title,
            check,
            human_check,
            command,
            fields,
        }) => {
            let (actor, req) = resolve_actor()?;
            let checks = build_checks(check, human_check, command)?;
            let patch = (*fields).patch(None)?;
            let id = store.create_issue(actor, req, title, checks, patch)?;
            println!("{id}");
        }
        Command::Issue(IssueCommand::Edit {
            issue,
            title,
            fields,
        }) => {
            let (actor, _) = resolve_actor()?;
            let patch = (*fields).patch(title)?;
            let id = store.edit_issue(actor, &issue, patch)?;
            println!("{id}");
        }
        Command::Issue(IssueCommand::Start { issue }) => {
            let (actor, _) = resolve_actor()?;
            if let Some(id) = store.start_issue(actor, &issue)? {
                println!("{id}");
            }
        }
        Command::Issue(IssueCommand::Close { issue }) => {
            let (actor, _) = resolve_actor()?;
            if let Some(id) = store.close_issue(actor, &issue)? {
                println!("{id}");
            }
        }
        Command::Issue(IssueCommand::Defer { issue }) => {
            if let Some(id) = store.defer_issue(Actor::Human, &issue)? {
                println!("{id}");
            }
        }
        Command::Issue(IssueCommand::Resume { issue }) => {
            if let Some(id) = store.resume_issue(Actor::Human, &issue)? {
                println!("{id}");
            }
        }
        Command::Issue(IssueCommand::Approve { issue, note }) => {
            let id = store.approve_issue(Actor::Human, &issue, note)?;
            println!("{id}");
        }
        Command::Session(SessionCommand::Attach {
            issue,
            harness,
            model,
            session_id,
        }) => {
            let (actor, _) = resolve_actor()?;
            let session = Session {
                harness,
                model,
                session_id,
            };
            if let Some(id) = store.attach_session(actor, &issue, session)? {
                println!("{id}");
            }
        }
        Command::Question(QuestionCommand::Ask { issue, prompt }) => {
            let id = store.ask_question(Actor::Agent, &issue, prompt)?;
            println!("{id}");
        }
        Command::Question(QuestionCommand::Answer {
            question,
            actor,
            answer,
        }) => {
            let id = store.answer_question(actor, &question, answer)?;
            println!("{id}");
        }
        Command::Hypothesis(HypothesisCommand::Add { statement, attempt }) => {
            let id = store.add_hypothesis(Actor::Agent, &attempt, statement)?;
            println!("{id}");
        }
        Command::Hypothesis(HypothesisCommand::Set { hypothesis, status }) => {
            let id = store.update_hypothesis(Actor::Agent, &hypothesis, status)?;
            println!("{id}");
        }
        Command::Observe(ObserveCommand::Runner {
            issue,
            slot,
            agent,
            status,
        }) => {
            if let Some(id) = store.observe_runner(&issue, &slot, agent, status)? {
                println!("{id}");
            }
        }
        Command::Observe(ObserveCommand::PullRequest { issue, status }) => {
            if let Some(id) = store.observe_pull_request(&issue, status)? {
                println!("{id}");
            }
        }
        Command::Observe(ObserveCommand::Worktree { issue, present }) => {
            if let Some(id) = store.observe_worktree(&issue, present)? {
                println!("{id}");
            }
        }
        Command::Verify {
            check,
            run: true,
            ..
        } => {
            let check_id = check.ok_or("--run requires --check <issue-id>#<n>")?;
            let snap = store.snapshot()?;
            let issue_id = check_id
                .split_once('#')
                .map(|(i, _)| i)
                .ok_or_else(|| format!("invalid check id {check_id}; expected <issue-id>#<n>"))?;
            let issue = snap
                .issues
                .get(issue_id)
                .ok_or_else(|| format!("unknown issue {issue_id}"))?;
            let found = issue
                .checks
                .iter()
                .find(|c| c.id == check_id)
                .ok_or_else(|| format!("unknown check {check_id}"))?;
            let check_cmd = found.gate.command().ok_or_else(|| {
                format!(
                    "check {check_id} has no declared command; use `daglite issue approve {issue_id}` for human checks"
                )
            })?;
            let mut cmd = std::process::Command::new("sh");
            cmd.args(["-lc", check_cmd]);
            if let Some(dir) = &issue.worktree_path {
                cmd.current_dir(dir);
            }
            let status = cmd
                .status()
                .map_err(|e| format!("failed to run check command {check_cmd:?}: {e}"))?;
            let code = status.code().unwrap_or(1);
            let outcome = if status.success() {
                CheckOutcome::Passed
            } else {
                CheckOutcome::Failed
            };
            let id = store.record_verification(
                Actor::Agent,
                VerificationTarget::Check(check_id),
                check_cmd.to_string(),
                format!("exit:{code}"),
                EvidenceTier::Verified,
                outcome,
                None,
            )?;
            println!("{id}");
            if !status.success() {
                return Err(format!("check command exited with status {code}"));
            }
        }
        Command::Verify {
            hypothesis,
            check,
            run: false,
            method,
            evidence,
            tier,
            outcome,
            reason,
        } => {
            let target = hypothesis
                .map(VerificationTarget::Hypothesis)
                .or(check.map(VerificationTarget::Check))
                .ok_or("--hypothesis or --check is required")?;
            let id = store.record_verification(
                Actor::Agent,
                target,
                method.ok_or("--method is required unless --run is passed")?,
                evidence.ok_or("--evidence is required unless --run is passed")?,
                tier.ok_or("--tier is required unless --run is passed")?,
                outcome.ok_or("--outcome is required unless --run is passed")?,
                reason,
            )?;
            println!("{id}");
        }
        Command::Ready { json: as_json } => {
            let snap = store.snapshot()?;
            let ready = snap.ready_issues();
            if as_json {
                let items: Vec<_> = ready
                    .iter()
                    .map(|id| {
                        let issue = &snap.issues[*id];
                        serde_json::json!({
                            "id": id,
                            "title": issue.title,
                            "priority": issue.priority,
                            "parent_id": issue.parent_id,
                        })
                    })
                    .collect();
                println!("{}", json(serde_json::to_string_pretty(&items))?);
            } else {
                for id in ready {
                    let issue = &snap.issues[id];
                    println!("{id}\t{}\t{}", word(issue.priority), issue.title);
                }
            }
        }
        Command::Events {
            since,
            json: as_json,
        } => {
            let events = store.events_since(since.as_deref())?;
            if as_json {
                println!("{}", json(serde_json::to_string_pretty(&events))?);
            } else {
                for e in events {
                    println!("{}\t{}\t{}", e.id, e.created_at, e.kind);
                }
            }
        }
        Command::Query {
            query,
            json: as_json,
        } => {
            let parsed = query::parse(&query)?;
            let nodes = store.snapshot()?.nodes(today());
            let shown = query::filter(&nodes, &parsed);
            if as_json {
                let listed: Vec<_> = shown
                    .iter()
                    .map(|s| serde_json::json!({"node": s.node, "matched": s.matched}))
                    .collect();
                println!("{}", json(serde_json::to_string_pretty(&listed))?);
            } else {
                for s in shown {
                    println!("{}", query::line(&s));
                }
            }
        }
        Command::Snapshot => {
            let snap = store.snapshot()?;
            println!("{}", json(serde_json::to_string_pretty(&snap))?);
        }
    }
    Ok(())
}
