use std::future::pending;
use std::io;
use std::sync::Arc;
use std::thread;

use anyhow::Result;
use brig_coordinator::{BoardListener, Clock, Coordinator, Paths, Stop};
use tokio::sync::oneshot;

use crate::alerts::refuse_real_alerts;

pub async fn run_coordinator_until_input_ends<B: Future<Output = ()>>(
    clock: Clock,
    board: impl FnOnce(Arc<Coordinator>, BoardListener, Stop) -> B,
    mut follow: impl FnMut(&str) -> Result<()> + Send + 'static,
) -> Result<()> {
    tracing_subscriber::fmt()
        .with_writer(io::stderr)
        .with_ansi(false)
        .init();
    let paths = Paths::from_environment()?;
    refuse_real_alerts(&paths)?;
    let (input, input_ended) = oneshot::channel();
    thread::spawn(move || {
        let mut lines = io::stdin().lines();
        input.send(lines.try_for_each(|line| follow(&line?)))
    });
    let coordinator = Box::pin(brig_coordinator::run(&paths, clock, board, pending()));
    tokio::select! {
        result = coordinator => Ok(result?),
        result = input_ended => result?,
    }
}
