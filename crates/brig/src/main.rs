mod client;
mod coordinator;
mod status;

use std::io::{self, Write};
use std::process::ExitCode;

use anyhow::Result;
use brig_board as _;
use brig_coordinator::{Paths, VERSION_AND_COMMIT};
use clap::{Args, Parser, Subcommand};

use crate::client::CallError;

const FAILED: u8 = 1;
const NOT_REACHABLE: u8 = 3;

#[derive(Parser)]
#[command(name = "brig", version = VERSION_AND_COMMIT)]
#[command(about = "Hands software tasks to sandboxed coding agents", long_about = None)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    #[command(subcommand, about = "Run the Coordinator")]
    Coordinator(CoordinatorCommand),
    #[command(about = "Show how the Coordinator is")]
    Status(Output),
}

#[derive(Subcommand)]
enum CoordinatorCommand {
    #[command(about = "Run the Coordinator in the foreground until Ctrl-C")]
    Run,
}

#[derive(Args)]
struct Output {
    #[arg(long, help = "Print JSON")]
    json: bool,
}

fn main() -> ExitCode {
    match run(&Cli::parse().command) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            let _ = writeln!(io::stderr(), "error: {}", format!("{error:#}").trim_end());
            ExitCode::from(exit_code(&error))
        }
    }
}

fn run(command: &Command) -> Result<()> {
    let paths = Paths::from_environment()?;
    match command {
        Command::Coordinator(CoordinatorCommand::Run) => coordinator::run(&paths),
        Command::Status(output) => status::show(&paths, output.json),
    }
}

fn exit_code(error: &anyhow::Error) -> u8 {
    match error.downcast_ref() {
        Some(CallError::NotRunning | CallError::NotReachable(_)) => NOT_REACHABLE,
        Some(CallError::Refused(_)) | None => FAILED,
    }
}
