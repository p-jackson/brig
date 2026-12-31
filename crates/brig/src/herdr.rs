use std::env;
use std::ffi::OsString;
use std::io::{self, ErrorKind};
use std::process::Command;
use std::time::Duration;

use anyhow::{Error, Result};

use crate::answer::answer_apart;
use crate::output::warn;

const PROGRAM: &str = "herdr";
const PANE: &str = "HERDR_PANE_ID";
const AGENT: (&str, &str) = ("HERDR_AGENT", "claude");
const SOURCE: &str = "brig";
const TIME_TO_ANSWER: Duration = Duration::from_secs(2);

pub struct HerdrPane {
    id: OsString,
    may_be_named: bool,
    is_settled: bool,
}

impl HerdrPane {
    pub fn around() -> Option<Self> {
        let id = env::var_os(PANE).filter(|id| !id.is_empty())?;
        Some(Self {
            id,
            may_be_named: false,
            is_settled: false,
        })
    }

    pub fn have_claude_read_in(command: &mut Command) {
        let (name, value) = AGENT;
        command.env(name, value);
    }

    pub async fn name(&mut self, worker: &str) {
        if self.is_settled {
            return;
        }
        let was_maybe_named = self.may_be_named;
        self.may_be_named = true;
        let named = self.report(&["--display-agent", worker]).await;
        let is_missing = named.as_ref().is_err_and(is_not_found);
        self.is_settled = named.is_ok() || is_missing;
        if is_missing {
            self.may_be_named = was_maybe_named;
        }
        if let Err(error) = named {
            warn(&format!("herdr was not told the Worker's name: {error:#}"));
        }
    }

    pub async fn clear_name(&self) {
        if !self.may_be_named {
            return;
        }
        if let Err(error) = self.report(&["--clear-display-agent"]).await {
            warn(&format!(
                "herdr was not told to forget the Worker's name: {error:#}"
            ));
        }
    }

    async fn report(&self, words: &[&str]) -> Result<()> {
        let mut command = Command::new(PROGRAM);
        command
            .args(["pane", "report-metadata"])
            .arg(&self.id)
            .args(["--source", SOURCE])
            .args(words);
        answer_apart(command, TIME_TO_ANSWER).await?;
        Ok(())
    }
}

fn is_not_found(error: &Error) -> bool {
    let cause = error.root_cause().downcast_ref::<io::Error>();
    cause.is_some_and(|cause| cause.kind() == ErrorKind::NotFound)
}
