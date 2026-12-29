use std::future::pending;
use std::io;
use std::thread;
use std::time::Duration;

use anyhow::Result;
use brig_board::Board;
use brig_coordinator::{Clock, Paths};
use jiff::Timestamp;
use tokio::sync::{oneshot, watch};

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_writer(io::stderr)
        .with_ansi(false)
        .init();
    let paths = Paths::from_environment()?;
    let board = Board::load()?;
    let board = |coordinator, listener, stop| board.serve(coordinator, listener, stop);
    let (time, clock) = watch::channel(Timestamp::now());
    let (input, input_ended) = oneshot::channel();
    thread::spawn(move || input.send(follow_input(&time)));
    tokio::select! {
        result = brig_coordinator::run(&paths, Clock::set_by(clock), board, pending()) => {
            Ok(result?)
        }
        result = input_ended => result?,
    }
}

fn follow_input(time: &watch::Sender<Timestamp>) -> Result<()> {
    for line in io::stdin().lines() {
        let seconds = Duration::from_secs(line?.parse()?);
        time.send_modify(|now| *now += seconds);
    }
    Ok(())
}
