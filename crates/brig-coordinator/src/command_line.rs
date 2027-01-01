use std::ffi::OsStr;
use std::io;
use std::process::{ExitStatus, Stdio};
use std::time::Duration;

use rustix::process::{Pid, Signal, kill_process_group};
use serde::Deserialize;
use tokio::process::{Child, Command};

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
    /// The program did not end in the time it has, and was killed.
    #[error("`{program}` did not end within {} seconds and was stopped", limit.as_secs())]
    TookTooLong {
        /// The program.
        program: String,
        /// The time it had.
        limit: Duration,
    },
}

impl CommandLine {
    pub(crate) fn new(program: &str, arguments: &[&str]) -> Self {
        Self {
            program: program.into(),
            arguments: arguments.iter().map(|&argument| argument.into()).collect(),
        }
    }

    pub(crate) fn program(&self) -> &str {
        &self.program
    }

    fn start(
        &self,
        arguments: impl IntoIterator<Item = impl AsRef<OsStr>>,
    ) -> Result<Child, CommandError> {
        Command::new(&self.program)
            .args(arguments)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .process_group(0)
            .spawn()
            .map_err(|source| self.not_started(source))
    }

    fn not_started(&self, source: io::Error) -> CommandError {
        CommandError::Start {
            program: self.program.clone(),
            source,
        }
    }

    fn ended(&self, status: io::Result<ExitStatus>) -> Result<(), CommandError> {
        let status = status.map_err(|source| self.not_started(source))?;
        if status.success() {
            return Ok(());
        }
        let program = self.program.clone();
        Err(CommandError::Failed { program, status })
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
    let arguments = command.arguments.iter().map(String::as_str);
    let mut child = command.start(arguments.chain([last_argument]))?;
    tokio::select! {
        status = child.wait() => command.ended(status),
        () = clock.sleep(TIME_TO_FAIL) => Ok(()),
    }
}

pub async fn run_filled_in(
    command: &CommandLine,
    values: &[(&str, &str)],
    limit: Duration,
    clock: &Clock,
) -> Result<(), CommandError> {
    let arguments = command.arguments.iter();
    let arguments = arguments.map(|argument| filled_in(argument, values));
    let mut running = Running(command.start(arguments)?);
    tokio::select! {
        status = running.0.wait() => command.ended(status),
        () = clock.sleep(limit) => {
            let program = command.program.clone();
            Err(CommandError::TookTooLong { program, limit })
        }
    }
}

struct Running(Child);

impl Drop for Running {
    fn drop(&mut self) {
        let id = self.0.id().and_then(|id| i32::try_from(id).ok());
        if let Some(group) = id.and_then(Pid::from_raw) {
            let _ = kill_process_group(group, Signal::KILL);
        }
    }
}

fn filled_in(argument: &str, values: &[(&str, &str)]) -> String {
    let mut filled = String::with_capacity(argument.len());
    let mut rest = argument;
    while let Some(letter) = rest.chars().next() {
        let found = values
            .iter()
            .find_map(|(placeholder, value)| Some((value, rest.strip_prefix(placeholder)?)));
        rest = if let Some((value, after)) = found {
            filled.push_str(value);
            after
        } else {
            filled.push(letter);
            rest.get(letter.len_utf8()..).unwrap_or_default()
        };
    }
    filled
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_value_is_plain_text_that_is_never_filled_in_again() {
        let values = [("{title}", "{body}"), ("{body}", "$(id) {title} \"';é")];
        for (argument, expected) in [
            ("{title}", "{body}"),
            ("{body}", "$(id) {title} \"';é"),
            (
                "--text={title}: {body}!",
                "--text={body}: $(id) {title} \"';é!",
            ),
            ("{{title}}{Title} {title é", "{{body}}{Title} {title é"),
            ("", ""),
        ] {
            assert_eq!(filled_in(argument, &values), expected);
        }
    }
}
