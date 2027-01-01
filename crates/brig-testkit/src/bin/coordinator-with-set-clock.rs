use std::io::{self, Write};
use std::time::Duration;

use anyhow::Result;
use brig_board::Board;
use brig_coordinator::Clock;
use brig_testkit::run_coordinator_until_input_ends;
use jiff::Timestamp;

#[tokio::main]
async fn main() -> Result<()> {
    let board = Board::load()?;
    let board = |coordinator, listener, stop| board.serve(coordinator, listener, stop);
    let (time, clock) = Clock::set_at(Timestamp::now());
    let follow = move |line: &str| {
        if let Some(seconds) = line.strip_prefix("sleep ") {
            time.sleep(Duration::from_secs(seconds.parse()?));
        } else {
            time.pass(Duration::from_secs(line.parse()?));
        }
        writeln!(io::stdout(), "moved")?;
        Ok(())
    };
    run_coordinator_until_input_ends(clock, board, follow).await
}
