mod alert;
mod answer;
mod attachment;
mod batch;
mod board;
mod changes;
mod claude_settings;
mod client;
mod coordinator;
mod embedded;
mod follow_up;
mod fresh_origin;
mod github_token;
mod herdr;
mod history;
mod leftover;
mod needs_you;
mod origin;
mod output;
mod pane;
mod project;
mod pull_requests;
mod refusal;
mod repo;
mod report;
mod review;
mod sbx;
mod signals;
mod skill;
#[cfg(test)]
mod skills;
mod status;
mod task;
mod terminal;
mod usage;
mod usage_by_stage;
mod verdict;
mod watched_path;
mod worker;
mod worker_list;
mod worker_open;

use std::io::{self, Write};
use std::process::ExitCode;

use anyhow::Result;
use brig_coordinator::{Paths, VERSION_AND_COMMIT};
use clap::{Args, Parser, Subcommand};
use jiff::civil::Date;

use crate::batch::BadBatch;
use crate::client::CallError;
use crate::signals::Signalled;

const FAILED: u8 = 1;
const BAD_USAGE: u8 = 2;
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
    #[command(
        subcommand,
        about = "Try out how the Coordinator tells you that you are needed"
    )]
    Alert(AlertCommand),
    #[command(about = "Open the board in your browser")]
    Board {
        #[command(subcommand)]
        command: Option<BoardCommand>,
    },
    #[command(subcommand, about = "Run the Coordinator and read its record")]
    Coordinator(CoordinatorCommand),
    #[command(
        subcommand,
        name = "follow-up",
        about = "List the Follow-ups and mark them as dealt with"
    )]
    FollowUp(FollowUpCommand),
    #[command(
        subcommand,
        about = "List and delete the review worktrees kept because you edited them"
    )]
    Leftover(LeftoverCommand),
    #[command(subcommand, about = "Create, rename and list Projects")]
    Project(ProjectCommand),
    #[command(subcommand, about = "Read what the Coordinator refused the Workers")]
    Refusal(RefusalCommand),
    #[command(
        subcommand,
        about = "Register, edit, remove, list and check Repositories, and refresh their tokens"
    )]
    Repo(RepoCommand),
    #[command(about = "Lay a Task's newest commits out in a worktree for you to read")]
    Review {
        #[arg(help = "The id of the Task")]
        task: i64,
        #[command(flatten)]
        output: Output,
    },
    #[command(subcommand, about = "Install the Lead's skills")]
    Skill(SkillCommand),
    #[command(about = "Show what needs you, and how the Coordinator is")]
    Status(Output),
    #[command(subcommand, about = "Add, edit, end and read Tasks")]
    Task(TaskCommand),
    #[command(
        subcommand,
        about = "Read what the Workers' Sessions spend, as Claude Code reports it"
    )]
    Usage(UsageCommand),
    #[command(
        subcommand,
        name = "watched-path",
        about = "Choose the file path patterns a Repository is watched by"
    )]
    WatchedPath(WatchedPathCommand),
    #[command(subcommand, about = "Make, open, list, recreate and remove Workers")]
    Worker(WorkerCommand),
}

#[derive(Subcommand)]
enum AlertCommand {
    #[command(about = "Send a sample Alert and say whether the command for it worked")]
    Test,
}

#[derive(Subcommand)]
enum BoardCommand {
    #[command(about = "End every board session")]
    SignOut,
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
enum FollowUpCommand {
    #[command(about = "List the Follow-ups that are not dealt with")]
    List {
        #[command(flatten)]
        filter: follow_up::Filter,
        #[command(flatten)]
        output: Output,
    },
    #[command(about = "Mark a Follow-up as dealt with")]
    Done { id: i64 },
    #[command(about = "Take that mark away, and with it which Task came of the Follow-up")]
    Undo { id: i64 },
}

#[derive(Subcommand)]
enum LeftoverCommand {
    #[command(about = "List the Leftovers, each with its Task and where it is")]
    List(Output),
    #[command(about = "Delete a Leftover, with what you changed in it")]
    Delete { id: i64 },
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
enum RefusalCommand {
    #[command(about = "List the Refusals, one row for each Worker and kind")]
    List(Output),
}

#[derive(Subcommand)]
enum RepoCommand {
    #[command(about = "Register a git checkout as a Repository")]
    Add(repo::Add),
    #[command(about = "Change what a Repository was registered with, except its name")]
    Edit {
        name: String,
        #[command(flatten)]
        edit: repo::Edit,
    },
    #[command(about = "Take a Repository away that no Worker and no unfinished Task uses")]
    Remove { name: String },
    #[command(about = "Check that a Repository's checkout is still clean")]
    Check { name: String },
    #[command(
        name = "refresh-token",
        about = "Have a new GitHub token reach a Repository's Workers at once"
    )]
    RefreshToken { name: String },
    #[command(about = "List the Repositories and what each was registered with")]
    List(Output),
}

#[derive(Subcommand)]
enum SkillCommand {
    #[command(about = "Write the Lead's skills to ~/.claude/skills, over what is there")]
    Install,
}

#[derive(Subcommand)]
enum TaskCommand {
    #[command(about = "Add a Task, or a batch of them, and print each id")]
    Add {
        #[command(flatten)]
        tasks: task::Add,
        #[command(flatten)]
        output: Output,
    },
    #[command(about = "Change the given fields of a Task that no Worker holds")]
    Edit {
        id: i64,
        #[command(flatten)]
        edit: task::Edit,
    },
    #[command(about = "End a Task for good, also when a Worker holds it")]
    Cancel {
        id: i64,
        #[arg(long, value_name = "TEXT", allow_hyphen_values = true)]
        #[arg(value_parser = task::parse_reason, help = "Why, kept on the record")]
        reason: Option<String>,
    },
    #[command(about = "Take a claimed Task from its Worker, so that it can be claimed again")]
    Release {
        id: i64,
        #[arg(long, value_name = "TEXT", allow_hyphen_values = true)]
        #[arg(value_parser = task::parse_reason, help = "Why, kept on the record")]
        reason: Option<String>,
    },
    #[command(about = "Tell a Task's Worker something, now or once one claims it")]
    Guide {
        id: i64,
        #[arg(long, value_name = "TEXT", allow_hyphen_values = true)]
        #[arg(value_parser = task::parse_message)]
        #[arg(help = "What to tell it, read from stdin when left out")]
        message: Option<String>,
    },
    #[command(about = "Answer the Verdict a Task waits on by sending it back with feedback")]
    SendBack {
        id: i64,
        #[arg(long, value_name = "TEXT", allow_hyphen_values = true)]
        #[arg(value_parser = task::parse_message)]
        #[arg(help = "What its Worker has to revise, read from stdin when left out")]
        message: Option<String>,
    },
    #[command(about = "Answer the Verdict a Task waits on by rejecting it, which ends the Task")]
    Reject {
        id: i64,
        #[arg(long, value_name = "TEXT", allow_hyphen_values = true)]
        #[arg(value_parser = task::parse_reason, help = "Why, kept on the record")]
        reason: Option<String>,
    },
    #[command(about = "List the Tasks and where each stands")]
    List {
        #[command(flatten)]
        filter: task::Filter,
        #[command(flatten)]
        output: Output,
    },
    #[command(about = "Show one Task in full")]
    Show {
        id: i64,
        #[command(flatten)]
        output: Output,
    },
    #[command(about = "Print one Attachment of a Task")]
    Attachment {
        id: i64,
        #[command(flatten)]
        output: Output,
    },
    #[command(about = "Show what the host side changed about one Task")]
    History {
        id: i64,
        #[command(flatten)]
        output: Output,
    },
}

#[derive(Subcommand)]
enum UsageCommand {
    #[command(about = "Write every request to the model to stdout, as CSV")]
    Export(usage::Filter),
    #[command(about = "Show what a Task's requests to the model add up to, by Stage")]
    Show {
        #[arg(help = "The id of the Task")]
        task: i64,
        #[command(flatten)]
        output: Output,
    },
}

#[derive(Subcommand)]
enum WatchedPathCommand {
    #[command(about = "Give a Repository a pattern of its own, such as 'docs/agents/**'")]
    Add {
        #[command(flatten)]
        path: watched_path::Named,
        #[arg(long, value_name = "TEXT", help = "Why it is there, in one line")]
        label: String,
    },
    #[command(about = "Take away a pattern a Repository has of its own")]
    Remove(watched_path::Named),
    #[command(about = "Switch a default pattern off for a Repository")]
    Off(watched_path::Named),
    #[command(about = "Switch a default pattern on again for a Repository")]
    On(watched_path::Named),
    #[command(about = "List the default patterns and a Repository's own")]
    List {
        #[arg(help = "The name of the Repository")]
        repo: String,
        #[command(flatten)]
        output: Output,
    },
}

#[derive(Subcommand)]
enum WorkerCommand {
    #[command(about = "Make a Worker, for a Repository or for none, in a new Sandbox of its own")]
    Add(worker::Add),
    #[command(about = "Open a Worker in this pane: one Session, when there is a Task for it")]
    Open {
        name: String,
        #[arg(
            long = "loop",
            help = "Wait for Tasks and give each one a Session of its own"
        )]
        is_looping: bool,
    },
    #[command(about = "List the Workers, how each is and the state of its Sandbox")]
    List(Output),
    #[command(about = "Take a Worker away, with its token and its Sandbox")]
    Remove {
        name: String,
        #[arg(
            long,
            help = "Also when it holds a Task: work it has not pushed is lost"
        )]
        force: bool,
    },
    #[command(about = "Remove a Worker and make it again, with what its Repository has now")]
    Recreate {
        name: String,
        #[arg(
            long,
            help = "Also when it holds a Task: work it has not pushed is lost"
        )]
        force: bool,
    },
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
            if let Some(signalled) = error.downcast_ref::<Signalled>() {
                return ExitCode::from(signalled.exit_code());
            }
            let _ = writeln!(io::stderr(), "error: {}", format!("{error:#}").trim_end());
            ExitCode::from(exit_code(&error))
        }
    }
}

fn run(command: Command) -> Result<()> {
    let paths = Paths::from_environment()?;
    match command {
        Command::Alert(AlertCommand::Test) => alert::test(&paths),
        Command::Board { command: None } => board::open(&paths),
        Command::Board {
            command: Some(BoardCommand::SignOut),
        } => board::sign_out(&paths),
        Command::Coordinator(command) => match command {
            CoordinatorCommand::Run => coordinator::run(&paths),
            CoordinatorCommand::History { since, output } => {
                history::show(&paths, since, output.json)
            }
        },
        Command::FollowUp(command) => match command {
            FollowUpCommand::List { filter, output } => {
                follow_up::list(&paths, filter, output.json)
            }
            FollowUpCommand::Done { id } => follow_up::mark(&paths, id, true),
            FollowUpCommand::Undo { id } => follow_up::mark(&paths, id, false),
        },
        Command::Leftover(command) => match command {
            LeftoverCommand::List(output) => leftover::list(&paths, output.json),
            LeftoverCommand::Delete { id } => leftover::delete(&paths, id),
        },
        Command::Project(command) => match command {
            ProjectCommand::Add { name } => project::add(&paths, name),
            ProjectCommand::Rename { old, new } => project::rename(&paths, old, new),
            ProjectCommand::List(output) => project::list(&paths, output.json),
        },
        Command::Refusal(RefusalCommand::List(output)) => refusal::list(&paths, output.json),
        Command::Repo(command) => match command {
            RepoCommand::Add(repository) => repo::add(&paths, repository),
            RepoCommand::Edit { name, edit } => repo::edit(&paths, &name, edit),
            RepoCommand::Remove { name } => repo::remove(&paths, name),
            RepoCommand::Check { name } => repo::check(&paths, &name),
            RepoCommand::RefreshToken { name } => github_token::refresh(&paths, &name),
            RepoCommand::List(output) => repo::list(&paths, output.json),
        },
        Command::Review { task, output } => review::open(&paths, task, output.json),
        Command::Skill(SkillCommand::Install) => skill::install(),
        Command::Status(output) => status::show(&paths, output.json),
        Command::Task(command) => match command {
            TaskCommand::Add { tasks, output } => task::add(&paths, tasks, output.json),
            TaskCommand::Edit { id, edit } => task::edit(&paths, id, edit),
            TaskCommand::Cancel { id, reason } => task::cancel(&paths, id, reason),
            TaskCommand::Release { id, reason } => task::release(&paths, id, reason),
            TaskCommand::Guide { id, message } => task::guide(&paths, id, message),
            TaskCommand::SendBack { id, message } => task::send_back(&paths, id, message),
            TaskCommand::Reject { id, reason } => task::reject(&paths, id, reason),
            TaskCommand::List { filter, output } => task::list(&paths, filter, output.json),
            TaskCommand::Show { id, output } => task::show(&paths, id, output.json),
            TaskCommand::Attachment { id, output } => attachment::show(&paths, id, output.json),
            TaskCommand::History { id, output } => history::show_task(&paths, id, output.json),
        },
        Command::Usage(UsageCommand::Export(filter)) => usage::export(&paths, &filter),
        Command::Usage(UsageCommand::Show { task, output }) => {
            usage_by_stage::show(&paths, task, output.json)
        }
        Command::WatchedPath(command) => match command {
            WatchedPathCommand::Add { path, label } => watched_path::add(&paths, path, label),
            WatchedPathCommand::Remove(path) => watched_path::remove(&paths, path),
            WatchedPathCommand::Off(path) => watched_path::switch_off(&paths, path),
            WatchedPathCommand::On(path) => watched_path::switch_on(&paths, path),
            WatchedPathCommand::List { repo, output } => {
                watched_path::list(&paths, &repo, output.json)
            }
        },
        Command::Worker(command) => match command {
            WorkerCommand::Add(worker) => worker::add(&paths, worker),
            WorkerCommand::Open { name, is_looping } => {
                worker_open::open(&paths, &name, is_looping)
            }
            WorkerCommand::List(output) => worker_list::list(&paths, output.json),
            WorkerCommand::Remove { name, force } => worker::remove(&paths, &name, force),
            WorkerCommand::Recreate { name, force } => worker::recreate(&paths, &name, force),
        },
    }
}

fn exit_code(error: &anyhow::Error) -> u8 {
    if error.is::<BadBatch>() {
        return BAD_USAGE;
    }
    match error.downcast_ref() {
        Some(CallError::NotRunning | CallError::NotReachable(_) | CallError::TookTooLong) => {
            NOT_REACHABLE
        }
        Some(CallError::Refused(_) | CallError::NotFound(_) | CallError::TooLong(_)) | None => {
            FAILED
        }
    }
}
