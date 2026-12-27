mod config;
mod event;
mod fold;
mod ingest;
mod store;

use std::process::ExitCode;

use clap::{ArgGroup, Parser, Subcommand};

use crate::event::*;
use crate::fold::State;
use crate::store::{Store, database_path};

#[derive(Parser)]
#[command(
    name = "herdr-graphs",
    about = "Record what agent sessions did and verified, and list what the human must do now"
)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    #[command(subcommand)]
    Task(TaskCommand),
    #[command(subcommand)]
    Hypothesis(HypothesisCommand),
    #[command(group(ArgGroup::new("target").required(true).args(["hypothesis", "criterion"])))]
    Verify {
        #[arg(long)]
        hypothesis: Option<String>,
        #[arg(long, help = "<task-id>#<n>")]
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
    Request(RequestCommand),
    #[command(subcommand)]
    Observe(ObserveCommand),
    #[command(about = "List open human requests, most urgent first")]
    Requests {
        #[arg(long)]
        json: bool,
    },
    #[command(about = "Print the folded state as JSON")]
    State,
    #[command(about = "Record the herdr plugin event in HERDR_PLUGIN_EVENT_JSON")]
    Hook,
    #[command(about = "Record what changed in herdr and linked PRs since the last observation")]
    Reconcile,
}

#[derive(Subcommand)]
enum TaskCommand {
    Add {
        #[arg(long)]
        by: By,
        #[arg(long)]
        title: String,
        #[arg(long)]
        dep: Vec<String>,
        #[arg(long, required = true)]
        done_when: Vec<String>,
        #[arg(
            long,
            value_name = "N=COMMAND",
            help = "Check command for the Nth --done-when"
        )]
        check: Vec<String>,
        #[command(flatten)]
        links: Links,
    },
    Link {
        task: String,
        #[arg(long)]
        by: By,
        #[command(flatten)]
        links: Links,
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
enum RequestCommand {
    Open {
        #[arg(long)]
        task: String,
        #[arg(long)]
        kind: RequestKind,
        #[arg(long)]
        ask: String,
        #[arg(long)]
        close_when: String,
    },
    #[command(about = "Close a request by hand, recorded as the human's decision")]
    Resolve {
        request: String,
        #[arg(long)]
        resolution: String,
    },
}

#[derive(Subcommand)]
enum ObserveCommand {
    Status {
        #[arg(long)]
        task: String,
        #[arg(long)]
        pane: String,
        #[arg(long)]
        agent: Option<String>,
        status: AgentStatus,
    },
    Pr {
        #[arg(long)]
        task: String,
        state: PrState,
    },
    Worktree {
        #[arg(long)]
        task: String,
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
            .ok_or(format!("--check {check}: no --done-when number {n}"))?;
        criterion.check = Some(command.into());
    }
    Ok(criteria)
}

fn event(command: Command) -> Result<(By, Body), String> {
    use Body::*;
    Ok(match command {
        Command::Task(TaskCommand::Add {
            by,
            title,
            dep,
            done_when,
            check,
            links,
        }) => (
            by,
            TaskCreated {
                title,
                deps: dep,
                done_when: criteria(done_when, check)?,
                links,
            },
        ),
        Command::Task(TaskCommand::Link { task, by, links }) => (by, TaskLinked { task, links }),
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
        Command::Request(RequestCommand::Open {
            task,
            kind,
            ask,
            close_when,
        }) => (
            By::Agent,
            RequestOpened {
                task,
                request_kind: kind,
                ask,
                close_when,
            },
        ),
        Command::Request(RequestCommand::Resolve {
            request,
            resolution,
        }) => (
            By::Human,
            RequestResolved {
                request,
                resolution,
            },
        ),
        Command::Observe(ObserveCommand::Status {
            task,
            pane,
            agent,
            status,
        }) => (
            By::Ingest,
            AgentStatusObserved {
                task,
                pane,
                agent,
                status,
            },
        ),
        Command::Observe(ObserveCommand::Pr { task, state }) => {
            (By::Ingest, PrObserved { task, state })
        }
        Command::Observe(ObserveCommand::Worktree { task, present }) => {
            (By::Ingest, WorktreeObserved { task, present })
        }
        Command::Requests { .. } | Command::State | Command::Hook | Command::Reconcile => {
            unreachable!("handled before an event is built")
        }
    })
}

fn run(command: Command) -> Result<(), String> {
    let mut store = Store::open(&database_path()?)?;
    let json = |value: serde_json::Result<String>| value.map_err(|e| e.to_string());
    match command {
        Command::Requests { json: as_json } => {
            let open = State::fold(&store.events()?)?.open_requests();
            if as_json {
                println!("{}", json(serde_json::to_string_pretty(&open))?);
            } else {
                for r in open {
                    println!("{:?}\t{}\t{}\t{}", r.kind, r.id, r.task, r.ask);
                }
            }
        }
        Command::State => {
            let state = State::fold(&store.events()?)?;
            println!("{}", json(serde_json::to_string_pretty(&state))?);
        }
        Command::Hook => ingest::hook(&mut store)?,
        Command::Reconcile => ingest::reconcile(&mut store, None)?,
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
            eprintln!("herdr-graphs: {error}");
            ExitCode::FAILURE
        }
    }
}
