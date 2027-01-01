use std::process::ExitCode;

use clap::Parser;
use daglite_core::cli::{Command, run};
use daglite_core::model::Requester;

#[derive(Parser)]
#[command(
    name = "daglite",
    about = "Track issues and acceptance checks in a normalized DAG"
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
