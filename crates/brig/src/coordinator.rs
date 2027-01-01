use std::io::{self, IsTerminal};

use anyhow::{Context, Result};
use brig_board::Board;
use brig_coordinator::{Clock, Paths};
use tokio::runtime::Builder;
use tokio::signal::unix::{SignalKind, signal};

use crate::embedded;

const BUILD_ASSETS: &str = if cfg!(debug_assertions) {
    "cargo xtask assets"
} else {
    "cargo xtask assets --release"
};

const STACK_OF_A_THREAD: usize = 8 * 1024 * 1024;

pub fn run(paths: &Paths) -> Result<()> {
    tracing_subscriber::fmt()
        .with_writer(io::stderr)
        .log_internal_errors(false)
        .with_ansi(io::stderr().is_terminal())
        .init();
    let mut runtime = Builder::new_multi_thread();
    runtime.enable_all().thread_stack_size(STACK_OF_A_THREAD);
    runtime.build()?.block_on(async {
        let mut interrupt = signal(SignalKind::interrupt())?;
        let mut terminate = signal(SignalKind::terminate())?;
        let stop = async {
            tokio::select! {
                _ = interrupt.recv() => {}
                _ = terminate.recv() => {}
            }
        };
        let board = load_board(paths)?;
        let board = |coordinator, listener, stop| board.serve(coordinator, listener, stop);
        Ok(Box::pin(brig_coordinator::run(paths, Clock::system(), board, stop)).await?)
    })
}

fn load_board(paths: &Paths) -> Result<Board> {
    let directory = paths.data_directory();
    let unpacked = embedded::unpack(directory).with_context(|| {
        let directory = directory.display();
        format!("could not unpack the kits and the board's assets under {directory}")
    })?;
    match unpacked {
        Some(unpacked) => {
            let assets = unpacked.assets();
            Board::load_from(&assets).with_context(|| {
                let assets = assets.display();
                format!("could not load the board's assets from {assets}")
            })
        }
        None => Board::load().with_context(|| {
            format!("could not load the board's assets, which `{BUILD_ASSETS}` builds")
        }),
    }
}
