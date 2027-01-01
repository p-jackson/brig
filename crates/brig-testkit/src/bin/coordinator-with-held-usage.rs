use std::sync::Arc;

use anyhow::{Result, ensure};
use brig_board::Board;
use brig_coordinator::{Clock, Coordinator};
use brig_testkit::run_coordinator_until_input_ends;
use tokio::sync::Notify;

#[tokio::main]
async fn main() -> Result<()> {
    let let_go = Arc::new(Notify::new());
    let is_let_go = Arc::clone(&let_go);
    let board = Board::load()?;
    let board = async |coordinator: Arc<Coordinator>, listener, stop| {
        let held = coordinator.hold_followed_usage(is_let_go.notified());
        tokio::join!(biased; held, board.serve(Arc::clone(&coordinator), listener, stop));
    };
    let follow = move |line: &str| {
        ensure!(line == "let go", "there is no {line:?} to do");
        let_go.notify_one();
        Ok(())
    };
    run_coordinator_until_input_ends(Clock::system(), board, follow).await
}
