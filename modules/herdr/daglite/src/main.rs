mod config;
mod ingest;
mod view;

use std::process::ExitCode;

use clap::{Parser, Subcommand};
use daglite_core::cli;
use daglite_core::store::{Store, database_path};

#[derive(Parser)]
#[command(
    name = "daglite",
    about = "Record what agent sessions did and verified, and query the DAG for what the human must do now",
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

fn run(command: Command) -> Result<(), String> {
    let store = || Store::open(&database_path()?);
    match command {
        Command::Core(command) => cli::run(command, &ingest::requester),
        Command::Hook => ingest::hook(&mut store()?),
        Command::Reconcile => ingest::reconcile(&mut store()?, None),
        Command::OpenPane => view::open(),
        Command::Pane => view::pane(&store()?),
        Command::PaneLines { query } => view::print_lines(&store()?, &query),
        Command::PanePreview { node } => view::print_preview(&store()?, &node),
        Command::Jump { issue } => view::jump(&store()?, &issue),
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
