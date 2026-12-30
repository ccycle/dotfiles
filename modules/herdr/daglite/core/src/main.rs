use std::process::ExitCode;

use clap::Parser;
use daglite_core::cli::{Command, run};
use daglite_core::event::Requester;

#[derive(Parser)]
#[command(
    name = "daglite",
    about = "Record issues, completion criteria, and verdicts, and query the DAG for what the human must do now"
)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

fn main() -> ExitCode {
    match run(Cli::parse().command, &|| Ok(Requester::Human)) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("daglite: {error}");
            ExitCode::FAILURE
        }
    }
}
