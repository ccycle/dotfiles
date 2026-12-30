use std::path::PathBuf;

use clap::{ArgGroup, Subcommand};

use crate::event::*;
use crate::fold::State;
use crate::query;
use crate::store::{Store, database_path};

#[derive(Subcommand)]
pub enum Command {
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
        #[arg(
            long,
            help = "Execute the criterion's declared check command and record the verdict automatically"
        )]
        run: bool,
        #[arg(long, help = "Command that was run")]
        method: Option<String>,
        #[arg(long, help = "Commit, PR, file:line, or output file path")]
        evidence: Option<String>,
        #[arg(long)]
        tier: Option<Tier>,
        #[arg(long)]
        verdict: Option<Verdict>,
        #[arg(long)]
        reason: Option<String>,
    },
    #[command(subcommand)]
    Session(SessionCommand),
    #[command(about = "Human-approve an issue (verifies manual criteria and closes open asks)")]
    Approve {
        issue: String,
        #[arg(long)]
        note: Option<String>,
    },
    #[command(subcommand)]
    Ask(AskCommand),
    #[command(about = "Record that the human saw an issue and leaves it until its next attempt")]
    Ack { issue: String },
    #[command(subcommand)]
    Observe(ObserveCommand),
    #[command(about = "List unblocked todo issues ordered by priority")]
    Ready {
        #[arg(long)]
        json: bool,
    },
    #[command(about = "List stored events for pull-based consumers")]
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
    #[command(about = "Print the folded state as JSON")]
    State,
}

#[derive(Subcommand)]
pub enum SessionCommand {
    #[command(about = "Attach an agent session (harness + session id) to an issue")]
    Attach {
        #[arg(long)]
        issue: String,
        #[arg(long)]
        harness: String,
        #[arg(long)]
        model: Option<String>,
        #[arg(long)]
        session: String,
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
pub enum IssueCommand {
    #[command(about = "Create an issue; prints its id")]
    Add {
        #[arg(long, value_parser = parse_title)]
        title: String,
        #[arg(long, help = "Completion criterion; a sub-issue may have none")]
        criterion: Vec<String>,
        #[arg(
            long,
            help = "Explicit human-gated criterion (promotes issue to waiting_human once agent criteria pass)"
        )]
        human_criterion: Vec<String>,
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
pub enum AskCommand {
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
pub enum ObserveCommand {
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

fn criteria(
    texts: Vec<String>,
    human_texts: Vec<String>,
    checks: Vec<String>,
) -> Result<Vec<Criterion>, String> {
    let mut criteria: Vec<Criterion> = texts
        .into_iter()
        .map(|text| Criterion {
            text,
            check: None,
            human: false,
        })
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
    criteria.extend(human_texts.into_iter().map(|text| Criterion {
        text,
        check: None,
        human: true,
    }));
    Ok(criteria)
}

fn event(
    command: Command,
    requester: &dyn Fn() -> Result<Requester, String>,
) -> Result<(By, Body), String> {
    use Body::*;
    let requester = || {
        let requested_by = requester()?;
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
            human_criterion,
            check,
            fields,
        }) => {
            let (by, requested_by) = requester()?;
            (
                by,
                IssueCreated {
                    requested_by,
                    completion_criteria: criteria(criterion, human_criterion, check)?,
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
            run: false,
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
                method: method.ok_or("--method is required unless --run is passed")?,
                evidence: evidence.ok_or("--evidence is required unless --run is passed")?,
                tier: tier.ok_or("--tier is required unless --run is passed")?,
                verdict: verdict.ok_or("--verdict is required unless --run is passed")?,
                reason,
            },
        ),
        Command::Session(SessionCommand::Attach {
            issue,
            harness,
            model,
            session,
        }) => (
            requester()?.0,
            SessionAttached {
                issue,
                agent: AgentRef {
                    harness,
                    model,
                    session: Some(session),
                },
            },
        ),
        Command::Approve { issue, note } => (By::Human, IssueApproved { issue, note }),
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
        | Command::Verify { run: true, .. }
        | Command::Ready { .. }
        | Command::Events { .. }
        | Command::Query { .. }
        | Command::State => {
            unreachable!("handled before an event is built")
        }
    })
}

pub fn today() -> chrono::NaiveDate {
    chrono::Local::now().date_naive()
}

pub fn run(
    command: Command,
    requester: &dyn Fn() -> Result<Requester, String>,
) -> Result<(), String> {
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
            let nodes = State::fold(&store.events()?)?.nodes(today());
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
        Command::Verify {
            criterion,
            run: true,
            ..
        } => {
            let criterion_id = criterion
                .ok_or("--run requires --criterion <issue-id>#<n>")?;
            let state = State::fold(&store.events()?)?;
            let issue_id = criterion_id
                .split_once('#')
                .map(|(i, _)| i)
                .ok_or(format!("invalid criterion id {criterion_id}; expected <issue-id>#<n>"))?;
            let issue = state
                .issues
                .get(issue_id)
                .ok_or(format!("unknown issue {issue_id}"))?;
            let found = issue
                .completion_criteria
                .iter()
                .find(|c| c.id == criterion_id)
                .ok_or(format!("unknown criterion {criterion_id}"))?;
            let check_cmd = found
                .check
                .clone()
                .ok_or(format!("criterion {criterion_id} has no declared check command; use `daglite approve {issue_id}` for manual gates"))?;
            let mut cmd = std::process::Command::new("sh");
            cmd.args(["-lc", &check_cmd]);
            if let Some(dir) = &issue.worktree_path {
                cmd.current_dir(dir);
            }
            let status = cmd
                .status()
                .map_err(|e| format!("failed to run check command {check_cmd:?}: {e}"))?;
            let code = status.code().unwrap_or(1);
            let verdict = if status.success() {
                Verdict::Verified
            } else {
                Verdict::NotVerified
            };
            let body = Body::VerificationRecorded {
                target: Target::Criterion(criterion_id),
                method: check_cmd,
                evidence: format!("exit:{code}"),
                tier: Tier::Verified,
                verdict,
                reason: None,
            };
            if let Some(id) = store.append(By::Agent, body)? {
                println!("{id}");
            }
            if !status.success() {
                return Err(format!("check command exited with status {code}"));
            }
        }
        Command::Ready { json: as_json } => {
            let state = State::fold(&store.events()?)?;
            let ready = state.ready_issues();
            if as_json {
                let items: Vec<_> = ready
                    .iter()
                    .map(|id| {
                        let issue = &state.issues[*id];
                        serde_json::json!({
                            "id": id,
                            "title": issue.title,
                            "priority": issue.priority,
                            "parent": issue.parent,
                        })
                    })
                    .collect();
                println!("{}", json(serde_json::to_string_pretty(&items))?);
            } else {
                for id in ready {
                    let issue = &state.issues[id];
                    println!(
                        "{id}	{}	{}",
                        crate::fold::word(issue.priority),
                        issue.title
                    );
                }
            }
        }
        Command::Events {
            since,
            json: as_json,
        } => {
            let all = store.events()?;
            let slice: &[Event] = match since.as_deref() {
                Some(cursor) => match all.iter().position(|e| e.id == cursor) {
                    Some(pos) => &all[pos + 1..],
                    None => return Err(format!("unknown event cursor {cursor}")),
                },
                None => &all[..],
            };
            if as_json {
                println!("{}", json(serde_json::to_string_pretty(&slice))?);
            } else {
                for e in slice {
                    let tagged = serde_json::to_value(&e.body).map_err(|err| err.to_string())?;
                    println!(
                        "{}	{}	{}",
                        e.id,
                        e.ts,
                        tagged["kind"].as_str().unwrap_or("unknown")
                    );
                }
            }
        }
        Command::State => {
            let state = State::fold(&store.events()?)?;
            println!("{}", json(serde_json::to_string_pretty(&state))?);
        }
        write => {
            let (by, body) = event(write, requester)?;
            if let Some(id) = store.append(by, body)? {
                println!("{id}");
            }
        }
    }
    Ok(())
}
