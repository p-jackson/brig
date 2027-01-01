use std::future::pending;
use std::io::{self, Write};
use std::thread;
use std::time::Duration;

use anyhow::Result;
use brig_board::Board;
use brig_coordinator::{Clock, ClockHands, Paths};
use brig_testkit::refuse_real_alerts;
use jiff::Timestamp;
use tokio::sync::oneshot;

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_writer(io::stderr)
        .with_ansi(false)
        .init();
    let paths = Paths::from_environment()?;
    refuse_real_alerts(&paths)?;
    let board = Board::load()?;
    let board = |coordinator, listener, stop| board.serve(coordinator, listener, stop);
    let (time, clock) = Clock::set_at(Timestamp::now());
    let (input, input_ended) = oneshot::channel();
    thread::spawn(move || input.send(follow_input(&time)));
    tokio::select! {
        result = brig_coordinator::run(&paths, clock, board, pending()) => {
            Ok(result?)
        }
        result = input_ended => result?,
    }
}

fn follow_input(time: &ClockHands) -> Result<()> {
    for line in io::stdin().lines() {
        let line = line?;
        if let Some(seconds) = line.strip_prefix("sleep ") {
            time.sleep(Duration::from_secs(seconds.parse()?));
        } else {
            time.pass(Duration::from_secs(line.parse()?));
        }
        writeln!(io::stdout(), "moved")?;
    }
    Ok(())
}
