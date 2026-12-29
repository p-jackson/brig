mod check_in;
mod client;
mod hello;
mod next;
mod sandbox;
mod tasks;

use std::io::{self, Write};
use std::process::ExitCode;

use anyhow::Result;
use brig_proto::RefusalKind;
use clap::{Parser, Subcommand};
use tokio::runtime::Builder;

use crate::client::{CallError, UsageError};

const FAILED: u8 = 1;
const BAD_USAGE: u8 = 2;
const NOT_REACHABLE: u8 = 3;

#[derive(Parser)]
#[command(name = "brig-worker", version)]
#[command(about = "Talks to the Coordinator from inside a Sandbox", long_about = None)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    #[command(about = "Ask the Coordinator which Worker this is")]
    Hello,
    #[command(about = "Claim a Task, or carry on with the one this Worker holds")]
    #[command(
        long_about = "Claim a Task, or carry on with the one this Worker holds.\n\n\
        When the Task is newly claimed, everything in ~/workspace is deleted first, and so is \
        what Claude remembers."
    )]
    Next,
    #[command(about = "Let the Coordinator hear from this Worker")]
    CheckIn,
    #[command(about = "List the Tasks in the Project of the Task this Worker holds")]
    Tasks,
    #[command(about = "Print one Task of that Project in full")]
    Task {
        #[arg(value_name = "ID", help = "Its id")]
        id: i64,
    },
}

fn main() -> ExitCode {
    match run(&Cli::parse().command) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            if let Some(refusal @ CallError::Refused { .. }) = error.downcast_ref() {
                let _ = writeln!(io::stdout(), "{refusal}");
            } else {
                let _ = writeln!(io::stderr(), "error: {}", format!("{error:#}").trim_end());
            }
            ExitCode::from(exit_code(&error))
        }
    }
}

fn run(command: &Command) -> Result<()> {
    let runtime = Builder::new_current_thread().enable_all().build()?;
    runtime.block_on(async {
        match command {
            Command::Hello => hello::run().await,
            Command::Next => next::run().await,
            Command::CheckIn => check_in::run().await,
            Command::Tasks => tasks::list().await,
            Command::Task { id } => tasks::show(*id).await,
        }
    })
}

fn exit_code(error: &anyhow::Error) -> u8 {
    if error.is::<UsageError>() {
        return BAD_USAGE;
    }
    match error.downcast_ref() {
        Some(
            CallError::NotReachable { .. }
            | CallError::Refused {
                kind: RefusalKind::TryAgain,
                ..
            },
        ) => NOT_REACHABLE,
        Some(CallError::Refused { .. }) | None => FAILED,
    }
}
