use std::io::{self, IsTerminal};

use anyhow::Result;
use brig_coordinator::{Clock, Paths};
use tokio::runtime::Runtime;
use tokio::signal::unix::{SignalKind, signal};

pub fn run(paths: &Paths) -> Result<()> {
    tracing_subscriber::fmt()
        .with_writer(io::stderr)
        .log_internal_errors(false)
        .with_ansi(io::stderr().is_terminal())
        .init();
    Runtime::new()?.block_on(async {
        let mut interrupt = signal(SignalKind::interrupt())?;
        let mut terminate = signal(SignalKind::terminate())?;
        let stop = async {
            tokio::select! {
                _ = interrupt.recv() => {}
                _ = terminate.recv() => {}
            }
        };
        Ok(brig_coordinator::run(paths, Clock::system(), stop).await?)
    })
}
