mod attachment;
mod changes;
mod check_in;
mod client;
mod clone;
mod hello;
mod moves;
mod next;
mod notes;
mod opened;
mod sandbox;
#[cfg(test)]
mod skills;
mod tasks;
mod verdict;
mod waiting;

use std::io::{self, Write};
use std::path::PathBuf;
use std::process::ExitCode;
use std::time::Duration;

use anyhow::Result;
use brig_proto::{LONGEST_HOLD, RefusalKind};
use clap::{Parser, Subcommand};
use tokio::runtime::Builder;

use crate::attachment::Label;
use crate::changes::{AREAS_HELP, DECLARE_HELP, PLAN_HELP, Values};
use crate::check_in::StopWork;
use crate::client::{CallError, NoLongerHeld, UsageError};
use crate::moves::{CHECKS_HELP, Checked, IMPLEMENT_HELP, SELF_REVIEW_HELP};
use crate::opened::OPENED_HELP;
use crate::tasks::print_accepted_next;
use crate::verdict::{VERDICT_HELP, print_causes};

const DEFAULT_HOLD: u64 = 100;
const FAILED: u8 = 1;
const BAD_USAGE: u8 = 2;
const NOT_REACHABLE: u8 = 3;
const NO_LONGER_HELD: u8 = 4;
const SPEAK_TO_THE_MODEL: u8 = 2;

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
        When the Task is newly claimed, what the last one left is deleted first. In a clone that is \
        every local branch, every stash and all uncommitted work, but no git-ignored file, and \
        `origin` is fetched. A Worker with no Repository loses everything in ~/workspace. What \
        Claude remembers is deleted too."
    )]
    Next,
    #[command(about = "Let the Coordinator hear from this Worker, as a hook after each tool call")]
    #[command(
        long_about = "Let the Coordinator hear from this Worker, as a hook after each tool call.\n\n\
        It calls at most once in 5 minutes and prints nothing. When the host side has ended this \
        Worker's Claim, it says so on standard error and exits 2, which is how a hook speaks to \
        the model, until the next `brig-worker next`."
    )]
    CheckIn,
    #[command(about = "Wait until something changes for the Task this Worker holds")]
    Wait {
        #[arg(long, value_name = "ID", help = "The Task this Worker holds")]
        task: i64,
        #[arg(long, value_name = "SECONDS", default_value_t = DEFAULT_HOLD)]
        #[arg(value_parser = clap::value_parser!(u64).range(1..=LONGEST_HOLD.as_secs()))]
        #[arg(help = "How long to wait while nothing changes")]
        hold: u64,
    },
    #[command(about = "Say that this Worker cannot carry on without the Operator")]
    Stuck {
        #[arg(long, value_name = "ID", help = "The Task this Worker holds")]
        task: i64,
        #[arg(long, value_name = "TEXT", allow_hyphen_values = true)]
        #[arg(help = "What the Operator has to know, in at most 2,000 bytes of plain text")]
        reason: String,
    },
    #[command(about = "Say that this Worker is no longer stuck and carries on")]
    Resume {
        #[arg(long, value_name = "ID", help = "The Task this Worker holds")]
        task: i64,
    },
    #[command(about = "List the Tasks in the Project of the Task this Worker holds")]
    Tasks,
    #[command(about = "Print one Task of that Project in full")]
    Task {
        #[arg(value_name = "ID", help = "Its id")]
        id: i64,
    },
    #[command(
        about = "Print one Attachment of that Task or of one it depends on, or what the Operator wrote"
    )]
    Attachment {
        #[arg(value_name = "ID", help = "Its id")]
        id: i64,
    },
    #[command(about = "Add a text file to the Task this Worker holds, and print its id")]
    Attach {
        #[arg(long, value_name = "ID", help = "The Task this Worker holds")]
        task: i64,
        #[arg(long, value_enum, help = "What kind of document it is")]
        label: Label,
        #[arg(long, value_name = "KEY")]
        #[arg(help = "The Change it is about, when it is not about the whole Task")]
        change: Option<String>,
        #[arg(help = "A file of plain text, which cannot be changed once it is added")]
        file: PathBuf,
    },
    #[command(about = "Add to what is declared about a Change of the Task this Worker holds")]
    #[command(after_long_help = format!("{DECLARE_HELP}{AREAS_HELP}"))]
    Declare {
        #[arg(long, value_name = "ID", help = "The Task this Worker holds")]
        task: i64,
        #[arg(long, value_name = "KEY", help = "The Change, by its key in the plan")]
        change: String,
        #[command(flatten)]
        values: Values,
    },
    #[command(
        about = "Hand in the plan, which ends the plan Stage, or another one that revises the split"
    )]
    #[command(after_long_help = format!("{PLAN_HELP}{AREAS_HELP}"))]
    Plan {
        #[arg(long, value_name = "ID", help = "The Task this Worker holds")]
        task: i64,
        #[arg(long, value_name = "ATTACHMENT")]
        #[arg(help = "The id of an Attachment labelled plan")]
        plan: i64,
        #[arg(help = "A TOML file with the Changes of a pull-request Task")]
        file: Option<PathBuf>,
    },
    #[command(about = "Say that a Change is built, which ends its implement Stage")]
    #[command(after_long_help = IMPLEMENT_HELP)]
    Implement {
        #[arg(long, value_name = "ID", help = "The Task this Worker holds")]
        task: i64,
        #[arg(long, value_name = "KEY", help = "The Change, by its key in the plan")]
        change: String,
        #[arg(long, value_name = "COMMIT")]
        #[arg(help = "The commit the Change starts from, in full; only the first Change needs it")]
        base: Option<String>,
        #[arg(long, value_name = "COMMIT")]
        #[arg(help = "The commit the Change ends at, in full [default: the clone's HEAD]")]
        head: Option<String>,
        #[arg(long, value_name = "ATTACHMENT")]
        #[arg(help = "The id of an Attachment labelled evidence")]
        evidence: i64,
    },
    #[command(about = "Say what the repository's checks said of a Change")]
    #[command(after_long_help = CHECKS_HELP)]
    Checks {
        #[arg(long, value_name = "ID", help = "The Task this Worker holds")]
        task: i64,
        #[arg(long, value_name = "KEY", help = "The Change, by its key in the plan")]
        change: String,
        #[arg(long, value_name = "COMMIT")]
        #[arg(help = "The commit they ran on, in full [default: the clone's HEAD]")]
        commit: Option<String>,
        #[arg(long, value_enum, help = "What they said, or that there are none")]
        result: Checked,
        #[arg(long, value_name = "ATTACHMENT")]
        #[arg(help = "The id of an Attachment labelled checks")]
        checks: i64,
    },
    #[command(about = "Hand in what this Worker's own reviewers said of a Change")]
    #[command(after_long_help = SELF_REVIEW_HELP)]
    SelfReview {
        #[arg(long, value_name = "ID", help = "The Task this Worker holds")]
        task: i64,
        #[arg(long, value_name = "KEY", help = "The Change, by its key in the plan")]
        change: String,
        #[arg(help = "A TOML file with the result of each reviewer")]
        file: PathBuf,
    },
    #[command(about = "Recommend to open the pull requests, or that the Operator reviews first")]
    #[command(after_long_help = VERDICT_HELP)]
    Verdict {
        #[arg(long, value_name = "ID", help = "The Task this Worker holds")]
        task: i64,
        #[arg(help = "A TOML file with the recommendation and what it says of each Change")]
        file: PathBuf,
    },
    #[command(about = "Say that the pull requests are open, which completes the Task")]
    #[command(after_long_help = OPENED_HELP)]
    Opened {
        #[arg(long, value_name = "ID", help = "The Task this Worker holds")]
        task: i64,
        #[arg(help = "A TOML file with the pull request of each Change")]
        file: PathBuf,
    },
    #[command(about = "Hand in the report, which completes the Task")]
    Report {
        #[arg(long, value_name = "ID", help = "The Task this Worker holds")]
        task: i64,
        #[arg(long, value_name = "ATTACHMENT")]
        #[arg(help = "The id of an Attachment labelled report")]
        report: i64,
        #[arg(long, value_name = "COMMIT")]
        #[arg(help = "The full id of a commit to keep on the host, for a prototype")]
        commit: Option<String>,
        #[arg(long, value_name = "NAME")]
        #[arg(help = "The prototype branch this Worker pushed, when the Task asked for one")]
        branch: Option<String>,
    },
}

fn main() -> ExitCode {
    match run(&Cli::parse().command) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            if let Some(refusal) = error.downcast_ref()
                && let CallError::Refused {
                    accepted_next,
                    causes,
                    ..
                } = refusal
            {
                let mut stdout = io::stdout().lock();
                let _ = writeln!(stdout, "{refusal}");
                let _ = print_causes(&mut stdout, causes);
                let _ = print_accepted_next(&mut stdout, accepted_next);
            } else if let Some(lost) = error.downcast_ref::<NoLongerHeld>() {
                let _ = writeln!(io::stdout(), "{lost}");
            } else if let Some(stop) = error.downcast_ref::<StopWork>() {
                let _ = writeln!(io::stderr(), "{stop}");
            } else {
                let _ = writeln!(io::stderr(), "error: {}", format!("{error:#}").trim_end());
            }
            ExitCode::from(exit_code(&error))
        }
    }
}

fn run(command: &Command) -> Result<()> {
    let runtime = Builder::new_current_thread().enable_all().build()?;
    let outcome = runtime.block_on(async {
        match command {
            Command::Hello => hello::run().await,
            Command::Next => next::run().await,
            Command::CheckIn => check_in::run().await,
            Command::Wait { task, hold } => waiting::wait(*task, Duration::from_secs(*hold)).await,
            Command::Stuck { task, reason } => waiting::stuck(*task, reason).await,
            Command::Resume { task } => waiting::resume(*task).await,
            Command::Tasks => tasks::list().await,
            Command::Task { id } => tasks::show(*id).await,
            Command::Attachment { id } => attachment::show(*id).await,
            Command::Attach {
                task,
                label,
                change,
                file,
            } => attachment::add(*task, *label, change.as_deref(), file).await,
            Command::Declare {
                task,
                change,
                values,
            } => changes::declare(*task, change, values).await,
            Command::Plan { task, plan, file } => moves::plan(*task, *plan, file.as_deref()).await,
            Command::Implement {
                task,
                change,
                base,
                head,
                evidence,
            } => {
                let (base, head) = (base.as_deref(), head.as_deref());
                moves::implement(*task, change, base, head, *evidence).await
            }
            Command::Checks {
                task,
                change,
                commit,
                result,
                checks,
            } => moves::checks(*task, change, commit.as_deref(), *result, *checks).await,
            Command::SelfReview { task, change, file } => {
                moves::self_review(*task, change, file).await
            }
            Command::Verdict { task, file } => verdict::make(*task, file).await,
            Command::Opened { task, file } => opened::make(*task, file).await,
            Command::Report {
                task,
                report,
                commit,
                branch,
            } => moves::report(*task, *report, commit.as_deref(), branch.as_deref()).await,
        }
    });
    runtime.shutdown_background();
    outcome
}

fn exit_code(error: &anyhow::Error) -> u8 {
    if error.is::<UsageError>() {
        return BAD_USAGE;
    }
    if error.is::<StopWork>() {
        return SPEAK_TO_THE_MODEL;
    }
    if error.is::<NoLongerHeld>() {
        return NO_LONGER_HELD;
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
