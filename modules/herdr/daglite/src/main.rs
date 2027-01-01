mod config;
mod graph_view;
mod ingest;
mod view;

use std::process::ExitCode;

use clap::{Parser, Subcommand};
use daglite_core::cli;
use daglite_core::store::{Store, database_path};

#[derive(Parser)]
#[command(
    name = "daglite",
    about = "Track issues, acceptance checks, and verifications in a normalized DAG",
    mut_subcommand("issue", |issue| issue.mut_subcommand("add", |add| add.about(
        "Create an issue; prints its id. The requester is read from HERDR_PANE_ID"
    )))
)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    #[command(flatten)]
    Core(cli::Command),
    #[command(about = "Record the herdr plugin event in HERDR_PLUGIN_EVENT_JSON")]
    Hook,
    #[command(
        about = "Record what changed in herdr and linked pull requests since the last observation"
    )]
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
    #[command(about = "Safely remove the worktree of a completed issue")]
    Cleanup { issue: String },
    #[command(about = "Notify the configured coordinator about an issue update")]
    NotifyCoordinator {
        issue: String,
        #[arg(long, default_value = "manual")]
        reason: String,
    },
    #[command(about = "Open the 2D DAG graph TUI as a herdr popup pane (plugin action)")]
    OpenGraph,
    #[command(about = "Interactive 2D node-edge DAG TUI with mobile-friendly horizontal panning")]
    Graph {
        #[arg(
            long,
            help = "Open with a built-in multi-node sample DAG without touching the DB"
        )]
        demo: bool,
        #[arg(
            long,
            help = "Render a single frame to stdout and exit (useful for snapshots/tests)"
        )]
        render: bool,
        #[arg(long, default_value_t = 80)]
        width: usize,
        #[arg(long, default_value_t = 24)]
        height: usize,
        #[arg(long, help = "Include completed issues in --render output")]
        show_completed: bool,
        #[arg(long, help = "Disable ANSI colors in --render output")]
        no_color: bool,
    },
}

fn run(command: Command) -> Result<(), String> {
    let store = || Store::open(&database_path()?);
    match command {
        Command::Core(command) => {
            let approved_issue = match &command {
                cli::Command::Issue(cli::IssueCommand::Approve { issue, .. }) => {
                    Some(issue.clone())
                }
                _ => None,
            };
            cli::run(command, &ingest::requester)?;
            if let Some(issue) = approved_issue {
                let _ = ingest::notify_coordinator(&mut store()?, &issue, "approved");
            }
            Ok(())
        }
        Command::Hook => ingest::hook(&mut store()?),
        Command::Reconcile => ingest::reconcile(&mut store()?, None),
        Command::OpenPane => view::open(),
        Command::Pane => view::pane(&store()?),
        Command::PaneLines { query } => view::print_lines(&store()?, &query),
        Command::PanePreview { node } => view::print_preview(&store()?, &node),
        Command::Jump { issue } => view::jump(&store()?, &issue),
        Command::Cleanup { issue } => ingest::cleanup_worktree(&mut store()?, &issue).map(drop),
        Command::NotifyCoordinator { issue, reason } => {
            ingest::notify_coordinator(&mut store()?, &issue, &reason)
        }
        Command::OpenGraph => view::open_entrypoint("graph"),
        Command::Graph {
            demo,
            render: true,
            width,
            height,
            show_completed,
            no_color,
        } => {
            let s = (!demo).then(store).transpose()?;
            graph_view::render_once(
                s.as_ref(),
                width,
                height,
                !show_completed && !demo,
                !no_color,
            )
        }
        Command::Graph {
            demo,
            render: false,
            ..
        } => {
            let mut s = (!demo).then(store).transpose()?;
            graph_view::run_interactive(s.as_mut())
        }
    }
}

fn main() -> ExitCode {
    match run(Cli::parse().command) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("daglite: {error}");
            ExitCode::FAILURE
        }
    }
}
