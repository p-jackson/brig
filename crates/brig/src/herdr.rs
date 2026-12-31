use std::env;
use std::ffi::OsString;
use std::process::Command;
use std::time::Duration;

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
}

impl HerdrPane {
    pub fn around() -> Option<Self> {
        let id = env::var_os(PANE).filter(|id| !id.is_empty())?;
        Some(Self {
            id,
            may_be_named: false,
        })
    }

    pub fn have_claude_read_in(command: &mut Command) {
        let (name, value) = AGENT;
        command.env(name, value);
    }

    pub async fn name_once(&mut self, worker: &str) {
        if self.may_be_named {
            return;
        }
        self.may_be_named = true;
        self.report(
            &["--display-agent", worker],
            "herdr was not told the Worker's name",
        )
        .await;
    }

    pub async fn clear_name(&mut self) {
        if self.may_be_named {
            self.report(
                &["--clear-display-agent"],
                "herdr was not told to forget the Worker's name",
            )
            .await;
        }
    }

    async fn report(&self, words: &[&str], failed: &str) {
        let mut command = Command::new(PROGRAM);
        command
            .args(["pane", "report-metadata"])
            .arg(&self.id)
            .args(["--source", SOURCE])
            .args(words);
        if let Err(error) = answer_apart(command, TIME_TO_ANSWER).await {
            warn(&format!("{failed}: {error:#}"));
        }
    }
}
