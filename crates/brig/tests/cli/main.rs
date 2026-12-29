mod board;
mod command_line;
mod configuration;
mod coordinator;
mod history;
mod project;
mod status;

use anyhow::Result;
use brig_testkit::BrigHome;

fn new_home() -> Result<BrigHome> {
    BrigHome::new(env!("CARGO_BIN_EXE_brig"))
}
