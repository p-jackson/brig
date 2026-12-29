mod command_line;
mod hello;
mod stopping;

use anyhow::Result;
use brig_testkit::{BrigHome, built_program};
use snapbox::cmd::Command;

fn new_home() -> Result<BrigHome> {
    BrigHome::new(built_program("brig", "brig")?)
}

fn brig_worker(home: &BrigHome, url: &str, token: &str) -> Command {
    home.command(env!("CARGO_BIN_EXE_brig-worker"))
        .env("BRIG_COORDINATOR_URL", url)
        .env("BRIG_WORKER_TOKEN", token)
}
