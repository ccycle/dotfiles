mod config;
mod event;
mod fold;
mod ingest;
mod query;
mod store;
mod view;

use std::path::PathBuf;
use std::process::ExitCode;

use clap::{ArgGroup, Parser, Subcommand};

use crate::event::*;
use crate::fold::State;
use crate::store::{Store, database_path};

#[derive(Parser)]
#[command(
    name = "herdr-graph",
    about = "Record what agent sessions did and verified, and query the DAG for what the human must do now"
)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    #[command(subcommand)]
    Issue(IssueCommand),
    #[command(subcommand)]
    Hypothesis(HypothesisCommand),
    #[command(group(ArgGroup::new("target").required(true).args(["hypothesis", "criterion"])))]
    Verify {
        #[arg(long)]
        hypothesis: Option<String>,
        #[arg(long, help = "<issue-id>#<n>")]
        criterion: Option<String>,
        #[arg(long, help = "Command that was run")]
        method: String,
        #[arg(long, help = "Commit, PR, file:line, or output file path")]
        evidence: String,
        #[arg(long)]
        tier: Tier,
        #[arg(long)]
        verdict: Verdict,
        #[arg(long)]
        reason: Option<String>,
    },
    #[command(subcommand)]
    Ask(AskCommand),
    #[command(about = "Record that the human saw an issue and leaves it until its next attempt")]
    Ack { issue: String },
    #[command(subcommand)]
    Observe(ObserveCommand),
    #[command(about = "Show the nodes matching a query, under their ancestors")]
    Query {
        #[arg(help = "key:value terms ANDed, -term, a | b, (groups), @saved (e.g. @human)")]
        query: String,
        #[arg(long)]
        json: bool,
    },
    #[command(about = "Print the folded state as JSON")]
    State,
    #[command(about = "Record the herdr plugin event in HERDR_PLUGIN_EVENT_JSON")]
    Hook,
    #[command(about = "Record what changed in herdr and linked PRs since the last observation")]
    Reconcile,
    #[command(about = "Open the query view as a herdr popup pane (plugin action)")]
    OpenPane,
    #[command(
        about = "Show an interactive query box over the DAG and reconcile in the background (plugin pane)"
    )]
    Pane,
    #[command(hide = true)]
    PaneLines { query: String },
    #[command(about = "Print the details of a node shown in the pane's preview")]
    PanePreview { node: String },
    #[command(about = "Focus the herdr workspace of an issue")]
    Jump { issue: String },
}

#[derive(clap::Args)]
struct IssueArgs {
    #[arg(long, value_parser = parse_description)]
    description: Option<String>,
    #[arg(long, help = "Parent issue id: makes this a sub-issue")]
    parent: Option<String>,
    #[arg(long)]
    blocked_by: Vec<String>,
    #[arg(long, help = "Assigned agent harness, e.g. claude")]
    assignee: Option<String>,
    #[arg(long, requires = "assignee")]
    assignee_model: Option<String>,
    #[arg(long, requires = "assignee", help = "Agent session id")]
    assignee_session: Option<String>,
    #[arg(long, help = "Worktree checkout; stored as its canonical real path")]
    worktree_path: Option<PathBuf>,
    #[arg(long)]
    priority: Option<Priority>,
    #[arg(long, value_parser = parse_date, help = "YYYY-MM-DD")]
    due_date: Option<String>,
    #[command(flatten)]
    links: Links,
}

impl IssueArgs {
    fn fields(self, title: Option<String>) -> Result<IssueFields, String> {
        let worktree_path = self
            .worktree_path
            .map(|p| {
                std::fs::canonicalize(&p)
                    .map(|real| real.to_string_lossy().into_owned())
                    .map_err(|e| format!("--worktree-path {}: {e}", p.display()))
            })
            .transpose()?;
        Ok(IssueFields {
            title,
            description: self.description,
            parent: self.parent,
            blocked_by: (!self.blocked_by.is_empty()).then_some(self.blocked_by),
            assignee: self.assignee.map(|harness| AgentRef {
                harness,
                model: self.assignee_model,
                session: self.assignee_session,
            }),
            worktree_path,
            priority: self.priority,
            due_date: self.due_date,
            links: self.links,
        })
    }
}

#[derive(Subcommand)]
enum IssueCommand {
    #[command(about = "Create an issue; prints its id. The requester is read from HERDR_PANE_ID")]
    Add {
        #[arg(long, value_parser = parse_title)]
        title: String,
        #[arg(long, help = "Completion criterion; a sub-issue may have none")]
        criterion: Vec<String>,
        #[arg(
            long,
            value_name = "N=COMMAND",
            help = "Check command for the Nth --criterion"
        )]
        check: Vec<String>,
        #[command(flatten)]
        fields: Box<IssueArgs>,
    },
    #[command(about = "Change the given fields of an issue; the others keep their values")]
    Edit {
        issue: String,
        #[arg(long, value_parser = parse_title)]
        title: Option<String>,
        #[command(flatten)]
        fields: Box<IssueArgs>,
    },
    #[command(about = "Mark an issue as being worked on")]
    Start { issue: String },
    #[command(about = "Mark an issue as done")]
    Close { issue: String },
    #[command(about = "Fail if `issue add` would reject this title or description; writes nothing")]
    Check {
        #[arg(long, value_parser = parse_title)]
        title: Option<String>,
        #[arg(long, value_parser = parse_description)]
        description: Option<String>,
    },
}

#[derive(Subcommand)]
enum HypothesisCommand {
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
enum AskCommand {
    #[command(about = "Ask the human something about an issue; prints the ask id")]
    Open {
        #[arg(long)]
        issue: String,
        ask: String,
    },
    #[command(about = "Record the human's answer, which closes the ask")]
    Answer {
        ask: String,
        #[arg(long)]
        by: By,
        #[arg(long)]
        answer: String,
    },
}

#[derive(Subcommand)]
enum ObserveCommand {
    Status {
        #[arg(long)]
        issue: String,
        #[arg(long)]
        pane: String,
        #[arg(long)]
        agent: Option<String>,
        status: AgentStatus,
    },
    Pr {
        #[arg(long)]
        issue: String,
        state: PrState,
    },
    Worktree {
        #[arg(long)]
        issue: String,
        #[arg(action = clap::ArgAction::Set)]
        present: bool,
    },
}

fn criteria(texts: Vec<String>, checks: Vec<String>) -> Result<Vec<Criterion>, String> {
    let mut criteria: Vec<Criterion> = texts
        .into_iter()
        .map(|text| Criterion { text, check: None })
        .collect();
    for check in checks {
        let (n, command) = check
            .split_once('=')
            .ok_or(format!("--check {check}: expected N=COMMAND"))?;
        let criterion = n
            .parse::<usize>()
            .ok()
            .and_then(|n| n.checked_sub(1))
            .and_then(|i| criteria.get_mut(i))
            .ok_or(format!("--check {check}: no --criterion number {n}"))?;
        criterion.check = Some(command.into());
    }
    Ok(criteria)
}

fn event(command: Command) -> Result<(By, Body), String> {
    use Body::*;
    let requester = || {
        let requested_by = ingest::requester()?;
        let by = match requested_by {
            Requester::Human => By::Human,
            Requester::Agent(_) => By::Agent,
        };
        Ok::<_, String>((by, requested_by))
    };
    Ok(match command {
        Command::Issue(IssueCommand::Add {
            title,
            criterion,
            check,
            fields,
        }) => {
            let (by, requested_by) = requester()?;
            (
                by,
                IssueCreated {
                    requested_by,
                    completion_criteria: criteria(criterion, check)?,
                    fields: (*fields).fields(Some(title))?,
                },
            )
        }
        Command::Issue(IssueCommand::Edit {
            issue,
            title,
            fields,
        }) => (
            requester()?.0,
            IssueEdited {
                issue,
                fields: (*fields).fields(title)?,
            },
        ),
        Command::Issue(IssueCommand::Start { issue }) => (requester()?.0, IssueStarted { issue }),
        Command::Issue(IssueCommand::Close { issue }) => (requester()?.0, IssueClosed { issue }),
        Command::Hypothesis(HypothesisCommand::Add { statement, attempt }) => {
            (By::Agent, HypothesisStated { attempt, statement })
        }
        Command::Hypothesis(HypothesisCommand::Set { hypothesis, status }) => {
            (By::Agent, HypothesisUpdated { hypothesis, status })
        }
        Command::Verify {
            hypothesis,
            criterion,
            method,
            evidence,
            tier,
            verdict,
            reason,
        } => (
            By::Agent,
            VerificationRecorded {
                target: hypothesis
                    .map(Target::Hypothesis)
                    .or(criterion.map(Target::Criterion))
                    .ok_or("--hypothesis or --criterion is required")?,
                method,
                evidence,
                tier,
                verdict,
                reason,
            },
        ),
        Command::Ask(AskCommand::Open { issue, ask }) => (By::Agent, AskOpened { issue, ask }),
        Command::Ask(AskCommand::Answer { ask, by, answer }) => (by, AskAnswered { ask, answer }),
        Command::Ack { issue } => (By::Human, Acked { issue }),
        Command::Observe(ObserveCommand::Status {
            issue,
            pane,
            agent,
            status,
        }) => (
            By::Ingest,
            AgentStatusObserved {
                issue,
                pane,
                agent,
                status,
            },
        ),
        Command::Observe(ObserveCommand::Pr { issue, state }) => {
            (By::Ingest, PrObserved { issue, state })
        }
        Command::Observe(ObserveCommand::Worktree { issue, present }) => {
            (By::Ingest, WorktreeObserved { issue, present })
        }
        Command::Issue(IssueCommand::Check { .. })
        | Command::Query { .. }
        | Command::State
        | Command::Hook
        | Command::Reconcile
        | Command::OpenPane
        | Command::Pane
        | Command::PaneLines { .. }
        | Command::PanePreview { .. }
        | Command::Jump { .. } => {
            unreachable!("handled before an event is built")
        }
    })
}

fn run(command: Command) -> Result<(), String> {
    if let Command::OpenPane = command {
        return view::open();
    }
    if let Command::Issue(IssueCommand::Check { .. }) = command {
        return Ok(());
    }
    let mut store = Store::open(&database_path()?)?;
    let json = |value: serde_json::Result<String>| value.map_err(|e| e.to_string());
    match command {
        Command::Query {
            query,
            json: as_json,
        } => {
            let query = query::parse(&query)?;
            let nodes = State::fold(&store.events()?)?.nodes(view::today());
            let shown = query::filter(&nodes, &query);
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
        Command::State => {
            let state = State::fold(&store.events()?)?;
            println!("{}", json(serde_json::to_string_pretty(&state))?);
        }
        Command::Hook => ingest::hook(&mut store)?,
        Command::Reconcile => ingest::reconcile(&mut store, None)?,
        Command::Pane => view::pane(&store)?,
        Command::PaneLines { query } => view::print_lines(&store, &query)?,
        Command::PanePreview { node } => view::print_preview(&store, &node)?,
        Command::Jump { issue } => view::jump(&store, &issue)?,
        write => {
            let (by, body) = event(write)?;
            if let Some(id) = store.append(by, body)? {
                println!("{id}");
            }
        }
    }
    Ok(())
}

fn main() -> ExitCode {
    match run(Cli::parse().command) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("herdr-graph: {error}");
            ExitCode::FAILURE
        }
    }
}
