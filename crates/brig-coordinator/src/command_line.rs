use std::io;
use std::process::{ExitStatus, Stdio};
use std::time::Duration;

use serde::Deserialize;
use tokio::process::Command;

use crate::Clock;

const TIME_TO_FAIL: Duration = Duration::from_secs(3);

/// A command from the configuration: a program and its first arguments. No shell reads it.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(try_from = "Vec<String>")]
pub struct CommandLine {
    program: String,
    arguments: Vec<String>,
}

/// Why a command from the configuration did not do its work. It never says what was added to it.
#[derive(Debug, thiserror::Error)]
pub enum CommandError {
    /// The program did not start.
    #[error("could not start `{program}`: {source}")]
    Start {
        /// The program.
        program: String,
        /// What the attempt ended in.
        source: io::Error,
    },
    /// The program said that it failed.
    #[error("`{program}` failed with {status}")]
    Failed {
        /// The program.
        program: String,
        /// How it ended.
        status: ExitStatus,
    },
}

impl CommandLine {
    pub(crate) fn of_one_word(program: &str) -> Self {
        Self {
            program: program.into(),
            arguments: Vec::new(),
        }
    }
}

impl TryFrom<Vec<String>> for CommandLine {
    type Error = &'static str;

    fn try_from(words: Vec<String>) -> Result<Self, Self::Error> {
        let mut words = words.into_iter();
        let program = words.next().filter(|program| !program.is_empty());
        Ok(Self {
            program: program.ok_or("expected a list that starts with a program")?,
            arguments: words.collect(),
        })
    }
}

pub async fn run_with(
    command: &CommandLine,
    last_argument: &str,
    clock: &Clock,
) -> Result<(), CommandError> {
    let not_started = |source| CommandError::Start {
        program: command.program.clone(),
        source,
    };
    let mut child = Command::new(&command.program)
        .args(&command.arguments)
        .arg(last_argument)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .process_group(0)
        .spawn()
        .map_err(not_started)?;
    let status = tokio::select! {
        status = child.wait() => status.map_err(not_started)?,
        () = clock.sleep(TIME_TO_FAIL) => return Ok(()),
    };
    if status.success() {
        return Ok(());
    }
    let program = command.program.clone();
    Err(CommandError::Failed { program, status })
}
