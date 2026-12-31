use std::io::{self, Write};
use std::time::Duration;

use anyhow::{Context, Result, bail};
use brig_coordinator::Paths;
use brig_proto::host::WorkStanding;
use rustix::process::{Pid, Signal, kill_process};
use tokio::process::{Child, Command};
use tokio::runtime::Runtime;
use tokio::task::block_in_place;
use tokio::time::timeout;

use crate::pane::Pane;
use crate::sbx::{Listing, Sandbox, State};
use crate::terminal::Terminal;

const TIME_TO_LET_GO: Duration = Duration::from_secs(5);

pub fn open(paths: &Paths, name: &str) -> Result<()> {
    Runtime::new()?.block_on(async {
        let (mut pane, standing) = Pane::open(paths, name).await?;
        if !has_work(&pane, name, standing)? {
            return Ok(());
        }
        let sandbox = Sandbox::of_worker(name);
        block_in_place(|| end_what_was_left(&sandbox, name))?;
        let standing = pane.hold_again().await?;
        if !has_work(&pane, name, standing)? {
            return Ok(());
        }
        run_session(&sandbox, &mut pane, standing).await
    })
}

fn has_work(pane: &Pane, worker: &str, standing: WorkStanding) -> Result<bool> {
    match standing {
        WorkStanding::NothingToDo => {
            writeln!(io::stdout(), "nothing to do for `{worker}`")?;
            Ok(false)
        }
        WorkStanding::Removed => Err(pane.removed()),
        WorkStanding::TaskClaimable | WorkStanding::HoldingTask => Ok(true),
        WorkStanding::Unspecified => bail!(
            "the running Coordinator gave an answer this command does not know: restart the \
             Coordinator"
        ),
    }
}

fn end_what_was_left(sandbox: &Sandbox, worker: &str) -> Result<()> {
    let state = sandbox.state(Some(&Listing::read()?));
    if state == State::Missing {
        bail!(
            "the Worker {worker} has no Sandbox any more: `brig worker recreate {worker}` makes a \
             new one"
        )
    }
    if state.may_be_running() {
        sandbox.end_what_runs_in_it().with_context(|| {
            let name = sandbox.name();
            format!("no Session is started, because the Sandbox {name} could not be stopped")
        })?;
    }
    Ok(())
}

async fn run_session(sandbox: &Sandbox, pane: &mut Pane, standing: WorkStanding) -> Result<()> {
    let terminal = Terminal::save();
    let mut session = Command::from(sandbox.session())
        .spawn()
        .context("could not start `sbx`")?;
    let ended = tokio::select! {
        ended = session.wait() => Ok(ended),
        lost = pane.hold_until_lost(standing) => {
            let_go_of(&mut session).await;
            Err(lost)
        }
    };
    terminal.restore();
    ended?.context("could not wait for `sbx run`")?;
    pane.check_not_lost().await
}

async fn let_go_of(session: &mut Child) {
    let id = session.id().and_then(|id| i32::try_from(id).ok());
    if let Some(process) = id.and_then(Pid::from_raw) {
        let _ = kill_process(process, Signal::TERM);
    }
    if timeout(TIME_TO_LET_GO, session.wait()).await.is_err() {
        let _ = session.kill().await;
    }
}
