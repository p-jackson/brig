use std::io::{self, Write};
use std::time::Duration;

use anyhow::{Context, Error, Result, anyhow, bail};
use brig_coordinator::Paths;
use brig_proto::host::{HoldPaneResponse, WorkStanding};
use rustix::process::{Pid, Signal, kill_process};
use tokio::process::{Child, Command};
use tokio::runtime::Runtime;
use tokio::select;
use tokio::time::{Instant, timeout};

use crate::output::warn;
use crate::pane::{Pane, is_over};
use crate::sbx::{Sandbox, State};
use crate::signals::{Signalled, Signals};
use crate::terminal::Terminal;

const TIME_TO_LET_GO: Duration = Duration::from_secs(5);
const TIME_TO_LEAVE: Duration = Duration::from_secs(30);
const SHORT_SESSION: Duration = Duration::from_secs(60);
const MOST_SHORT_SESSIONS: u32 = 3;

struct Opened {
    worker: String,
    is_looping: bool,
    pane: Pane,
    sandbox: Sandbox,
    terminal: Terminal,
    session: Option<Child>,
}

#[derive(Default)]
struct ShortSessions {
    in_a_row: u32,
}

pub fn open(paths: &Paths, name: &str, is_looping: bool) -> Result<()> {
    Runtime::new()?.block_on(async {
        let (pane, answer) = Pane::open(paths, name, is_looping).await?;
        let mut signals = Signals::listen()?;
        let mut opened = Opened {
            worker: name.into(),
            is_looping,
            pane,
            sandbox: Sandbox::of_worker(name),
            terminal: Terminal::save(),
            session: None,
        };
        let signalled = select! {
            biased;
            signalled = signals.next() => signalled,
            ended = opened.work(answer) => return ended,
        };
        opened.leave().await;
        Err(signalled.into())
    })
}

impl Opened {
    async fn work(&mut self, mut answer: HoldPaneResponse) -> Result<()> {
        let mut short_sessions = ShortSessions::default();
        let mut is_clean = false;
        loop {
            if answer.standing() == WorkStanding::NothingToDo {
                if !self.is_looping {
                    writeln!(io::stdout(), "nothing to do for `{}`", self.worker)?;
                    return Ok(());
                }
                writeln!(io::stdout(), "waiting for a Task for `{}`", self.worker)?;
                answer = self.pane.hold_until_another(answer).await?;
                is_clean = false;
                continue;
            }
            if !is_clean {
                self.end_what_was_left().await?;
                answer = self.pane.hold_again().await?;
                is_clean = true;
                continue;
            }

            let started = Instant::now();
            let mut is_task_over = true;
            if self.run_session(&mut answer).await? {
                let lasted = started.elapsed();
                self.terminal.restore();
                if self.terminal.is_gone() {
                    self.leave().await;
                    return Err(Signalled::HANGUP.into());
                }
                if !self.is_looping {
                    return self.pane.check_not_lost().await;
                }
                let known = answer;
                answer = self.pane.hold_again().await?;
                is_task_over = is_over(known, answer);
                if !is_task_over && short_sessions.are_too_many_with(lasted) {
                    return Err(self.gave_up(answer));
                }
            }
            if is_task_over {
                let ended = self.end_session().await;
                ended.with_context(|| self.no_session())?;
                short_sessions = ShortSessions::default();
                answer = self.pane.hold_again().await?;
            } else {
                is_clean = answer.standing() == WorkStanding::HoldingTask;
            }
        }
    }

    async fn end_what_was_left(&self) -> Result<()> {
        let state = self.sandbox.state_now().await?;
        if state == State::Missing {
            bail!(
                "the Worker {0} has no Sandbox any more: `brig worker recreate {0}` makes a new one",
                self.worker
            )
        }
        if state.may_be_running() {
            let ended = self.sandbox.end_what_runs_in_it().await;
            ended.with_context(|| self.no_session())?;
        }
        Ok(())
    }

    fn no_session(&self) -> String {
        let name = self.sandbox.name();
        format!("no Session is started, because the Sandbox {name} could not be stopped")
    }

    async fn run_session(&mut self, known: &mut HoldPaneResponse) -> Result<bool> {
        let command = if self.is_looping {
            self.sandbox.session_that_works()
        } else {
            self.sandbox.session()
        };
        let session = Command::from(command).spawn();
        let session = self
            .session
            .insert(session.context("could not start `sbx`")?);
        let lost = select! {
            ended = session.wait() => {
                ended.context("could not wait for `sbx run`")?;
                return Ok(true);
            }
            over = self.pane.hold_until_over(known) => match over {
                Ok(()) => return Ok(false),
                Err(lost) => lost,
            },
        };
        self.let_go_of_session().await;
        Err(lost)
    }

    async fn end_session(&mut self) -> Result<()> {
        let _ = self.sandbox.end_claude().await;
        if let Some(session) = &mut self.session {
            let _ = timeout(TIME_TO_LET_GO, session.wait()).await;
        }
        let stopped = self.sandbox.stop().await;
        self.let_go_of_session().await;
        stopped
    }

    async fn let_go_of_session(&mut self) {
        if let Some(mut session) = self.session.take() {
            let id = session.id().and_then(|id| i32::try_from(id).ok());
            if let Some(process) = id.and_then(Pid::from_raw) {
                let _ = kill_process(process, Signal::TERM);
            }
            if timeout(TIME_TO_LET_GO, session.wait()).await.is_err() {
                let _ = session.kill().await;
            }
        }
        self.terminal.restore();
    }

    async fn leave(&mut self) {
        if self.session.is_none() {
            return;
        }
        if self.pane.is_lost().await {
            self.let_go_of_session().await;
            return;
        }
        let name = self.sandbox.name().to_owned();
        let ended = timeout(TIME_TO_LEAVE, self.end_session()).await;
        let ended = ended.unwrap_or_else(|_| Err(anyhow!("`sbx` did not answer in time")));
        self.terminal.restore();
        if let Err(error) = ended {
            warn(&format!(
                "the Sandbox {name} could not be stopped: {error:#}"
            ));
        }
    }

    fn gave_up(&self, answer: HoldPaneResponse) -> Error {
        let left = match answer.task_id {
            Some(task) => format!("it still holds Task {task}"),
            None => "none of them claimed a Task".into(),
        };
        anyhow!(
            "gave up on the Worker {}: {MOST_SHORT_SESSIONS} Sessions in a row each ended within \
             {} seconds, and {left}",
            self.worker,
            SHORT_SESSION.as_secs()
        )
    }
}

impl ShortSessions {
    fn are_too_many_with(&mut self, lasted: Duration) -> bool {
        self.in_a_row = if lasted < SHORT_SESSION {
            self.in_a_row + 1
        } else {
            0
        };
        self.in_a_row >= MOST_SHORT_SESSIONS
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_short_sessions_in_a_row_are_too_many() {
        let [short, long] = [59, 60].map(Duration::from_secs);
        let mut sessions = ShortSessions::default();
        for lasted in [short, short, long, short, short] {
            assert!(!sessions.are_too_many_with(lasted));
        }
        assert!(sessions.are_too_many_with(short));
    }
}
