mod client;
mod coordinator;
mod embedded;
mod history;
mod output;
mod project;
mod skill;
mod status;

use std::io::{self, Write};
use std::process::ExitCode;

use anyhow::Result;
use brig_coordinator::{Paths, VERSION_AND_COMMIT};
use clap::{Args, Parser, Subcommand};
use jiff::civil::Date;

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
    #[command(subcommand, about = "Run the Coordinator and read its record")]
    Coordinator(CoordinatorCommand),
    #[command(subcommand, about = "Create, rename and list Projects")]
    Project(ProjectCommand),
    #[command(subcommand, about = "Install the Lead's skills")]
    Skill(SkillCommand),
    #[command(about = "Show how the Coordinator is")]
    Status(Output),
}

#[derive(Subcommand)]
enum CoordinatorCommand {
    #[command(about = "Run the Coordinator in the foreground until Ctrl-C")]
    Run,
    #[command(about = "Show the record of what the host side changed")]
    History {
        #[arg(long, value_name = "DATE", value_parser = history::parse_date)]
        #[arg(help = "Start from this day, such as 2026-12-29")]
        since: Option<Date>,
        #[command(flatten)]
        output: Output,
    },
}

#[derive(Subcommand)]
enum ProjectCommand {
    #[command(about = "Create a Project")]
    Add { name: String },
    #[command(about = "Give a Project another name")]
    Rename { old: String, new: String },
    #[command(about = "List the Projects")]
    List(Output),
}

#[derive(Subcommand)]
enum SkillCommand {
    #[command(about = "Write the Lead's skills to ~/.claude/skills, over what is there")]
    Install,
}

#[derive(Args)]
struct Output {
    #[arg(long, help = "Print JSON")]
    json: bool,
}

fn main() -> ExitCode {
    match run(Cli::parse().command) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            let _ = writeln!(io::stderr(), "error: {}", format!("{error:#}").trim_end());
            ExitCode::from(exit_code(&error))
        }
    }
}

fn run(command: Command) -> Result<()> {
    let paths = Paths::from_environment()?;
    match command {
        Command::Coordinator(command) => match command {
            CoordinatorCommand::Run => coordinator::run(&paths),
            CoordinatorCommand::History { since, output } => {
                history::show(&paths, since, output.json)
            }
        },
        Command::Project(command) => match command {
            ProjectCommand::Add { name } => project::add(&paths, name),
            ProjectCommand::Rename { old, new } => project::rename(&paths, old, new),
            ProjectCommand::List(output) => project::list(&paths, output.json),
        },
        Command::Skill(SkillCommand::Install) => skill::install(),
        Command::Status(output) => status::show(&paths, output.json),
    }
}

fn exit_code(error: &anyhow::Error) -> u8 {
    match error.downcast_ref() {
        Some(CallError::NotRunning | CallError::NotReachable(_)) => NOT_REACHABLE,
        Some(CallError::Refused(_) | CallError::TooLong(_)) | None => FAILED,
    }
}
