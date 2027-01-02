use std::io::{self, Write};
use std::time::Duration;

use anyhow::{Context, Error, Result, anyhow, bail};
use brig_coordinator::Paths;
use brig_proto::host::{HoldPaneResponse, WorkStanding};
use rustix::process::{Pid, Signal, kill_process};
use tokio::process::{Child, Command};
use tokio::runtime::Runtime;
use tokio::select;
use tokio::time::{Instant, sleep_until, timeout};

use crate::fresh_origin::FreshOrigin;
use crate::herdr::HerdrPane;
use crate::output::warn;
use crate::pane::{Pane, is_over};
use crate::sbx::{Sandbox, State};
use crate::signals::{Signalled, Signals};
use crate::terminal::Terminal;

const TIME_TO_LET_GO: Duration = Duration::from_secs(5);
const TIME_TO_DETACH: Duration = Duration::from_secs(2);
const TIME_TO_SEND_ITS_USAGE: Duration = Duration::from_secs(1);
const SHORT_SESSION: Duration = Duration::from_secs(60);
const MOST_SHORT_SESSIONS: u32 = 3;

struct Opened {
    worker: String,
    is_looping: bool,
    pane: Pane,
    herdr: Option<HerdrPane>,
    sandbox: Sandbox,
    terminal: Terminal,
    session: Option<Child>,
    is_lost: bool,
    origin: FreshOrigin,
}

enum Ended {
    ByTheOperator,
    WithItsTerminal,
    WithItsTask,
    BeforeItsTask {
        lasted: Duration,
        answer: HoldPaneResponse,
    },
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
            herdr: HerdrPane::around(),
            sandbox: Sandbox::of_worker(name),
            terminal: Terminal::save(),
            session: None,
            is_lost: false,
            origin: FreshOrigin::default(),
        };
        let ended = select! {
            biased;
            signalled = signals.next() => Err(signalled),
            ended = opened.work(answer) => Ok(ended),
        };
        let ended = match ended {
            Ok(ended) => ended,
            Err(signalled) => {
                opened.leave().await;
                Err(signalled.into())
            }
        };
        if let Some(herdr) = &opened.herdr {
            herdr.clear_name().await;
        }
        ended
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
                short_sessions = ShortSessions::default();
                is_clean = false;
                continue;
            }
            if !is_clean {
                self.end_what_was_left().await?;
                answer = self.pane.hold_again().await?;
                is_clean = true;
                continue;
            }

            match self.run_session(answer).await? {
                Ended::ByTheOperator => return Ok(()),
                Ended::WithItsTerminal => {
                    self.leave().await;
                    return Err(Signalled::HANGUP.into());
                }
                Ended::WithItsTask => {
                    let ended = self.end_what_runs().await;
                    ended.with_context(|| self.no_session())?;
                    short_sessions = ShortSessions::default();
                    answer = self.pane.hold_again().await?;
                }
                Ended::BeforeItsTask {
                    lasted,
                    answer: newest,
                } => {
                    answer = newest;
                    if short_sessions.are_too_many_with(lasted) {
                        return Err(self.gave_up(answer));
                    }
                    is_clean = answer.standing() == WorkStanding::HoldingTask;
                }
            }
        }
    }

    async fn end_what_was_left(&mut self) -> Result<()> {
        let state = self.sandbox.state_now().await?;
        if state == State::Missing {
            bail!(
                "the Worker {0} has no Sandbox any more: `brig worker recreate {0}` makes a new one",
                self.worker
            )
        }
        if state.may_be_running() {
            let ended = self.end_what_runs().await;
            ended.with_context(|| self.no_session())?;
        }
        Ok(())
    }

    fn no_session(&self) -> String {
        let name = self.sandbox.name();
        format!("no Session is started, because the Sandbox {name} could not be stopped")
    }

    async fn run_session(&mut self, mut known: HoldPaneResponse) -> Result<Ended> {
        let mut command = if self.is_looping {
            self.sandbox.session_that_works()
        } else {
            self.sandbox.session()
        };
        if let Some(herdr) = &mut self.herdr {
            herdr.name(&self.worker).await;
            HerdrPane::have_claude_read_in(&mut command);
        }
        let started = Instant::now();
        let session = Command::from(command).spawn();
        let session = self
            .session
            .insert(session.context("could not start `sbx`")?);
        let _fetches = self.origin.keep(self.pane.client(), &self.worker);
        let mut pane = self.pane.clone();
        let mut over = Box::pin(self.pane.hold_until_over(&mut known));
        let lost = select! {
            ended = session.wait() => {
                let lasted = started.elapsed();
                self.terminal.restore();
                self.origin.say_what_failed();
                ended.context("could not wait for `sbx run`")?;
                if self.terminal.is_gone() {
                    return Ok(Ended::WithItsTerminal);
                }
                if !self.is_looping {
                    pane.check_not_lost().await?;
                    return Ok(Ended::ByTheOperator);
                }
                let answer = pane.hold_again().await?;
                drop(over);
                return Ok(if is_over(known, answer) {
                    Ended::WithItsTask
                } else {
                    Ended::BeforeItsTask { lasted, answer }
                });
            }
            over = &mut over => match over {
                Ok(()) => return Ok(Ended::WithItsTask),
                Err(lost) => lost,
            },
        };
        drop(over);
        self.is_lost = true;
        self.let_go_of_session().await;
        Err(lost)
    }

    async fn end_what_runs(&mut self) -> Result<()> {
        let has_ended_claude = self.sandbox.end_claude().await.is_ok();
        let asked = Instant::now();
        if let Some(session) = &mut self.session {
            let _ = timeout(TIME_TO_LET_GO, session.wait()).await;
        }
        if has_ended_claude {
            sleep_until(asked + TIME_TO_SEND_ITS_USAGE).await;
        }
        let stopped = self.sandbox.stop().await;
        self.let_go_of_session().await;
        stopped
    }

    async fn let_go_of_session(&mut self) {
        let Some(session) = &mut self.session else {
            return;
        };
        let id = session.id().and_then(|id| i32::try_from(id).ok());
        if let Some(process) = id.and_then(Pid::from_raw) {
            let _ = kill_process(process, Signal::TERM);
        }
        if timeout(TIME_TO_DETACH, session.wait()).await.is_err() {
            let _ = session.kill().await;
        }
        self.session = None;
        self.terminal.restore();
        self.origin.say_what_failed();
    }

    async fn leave(&mut self) {
        if self.session.is_none() {
            return;
        }
        if self.is_lost || self.pane.is_lost().await {
            self.let_go_of_session().await;
        } else if let Err(error) = self.end_what_runs().await {
            let name = self.sandbox.name();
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
