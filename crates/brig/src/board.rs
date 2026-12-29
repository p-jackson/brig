use std::io::{self, Write};

use anyhow::Result;
use brig_coordinator::Paths;
use brig_proto::host::{EndBoardSessionsRequest, OpenBoardRequest};

use crate::client::call;

pub fn open(paths: &Paths) -> Result<()> {
    call(paths, async |client| {
        client.open_board(OpenBoardRequest {}).await
    })?;
    writeln!(io::stdout(), "opened")?;
    Ok(())
}

pub fn sign_out(paths: &Paths) -> Result<()> {
    call(paths, async |client| {
        client.end_board_sessions(EndBoardSessionsRequest {}).await
    })?;
    Ok(())
}
