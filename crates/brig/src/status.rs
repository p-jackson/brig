use std::io::{self, Write};

use anyhow::Result;
use brig_coordinator::{COMMIT, Paths, VERSION};
use brig_proto::host::{GetStatusRequest, GetStatusResponse};
use serde::Serialize;
use tokio::runtime::Runtime;

use crate::client::{CallError, connect};

#[derive(Serialize)]
struct Report {
    reachable: bool,
    version: String,
    commit: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    protocol_version: Option<u32>,
}

pub fn show(paths: &Paths, json: bool) -> Result<()> {
    match Runtime::new()?.block_on(get_status(paths)) {
        Ok(status) => print(&Report::of_the_coordinator(status), json),
        Err(error @ CallError::Refused(_)) => Err(error.into()),
        Err(error) => {
            let _ = print(&Report::of_this_program(), json);
            Err(error.into())
        }
    }
}

async fn get_status(paths: &Paths) -> Result<GetStatusResponse, CallError> {
    let mut client = connect(paths).await?;
    Ok(client.get_status(GetStatusRequest {}).await?.into_inner())
}

impl Report {
    fn of_the_coordinator(status: GetStatusResponse) -> Self {
        Self {
            reachable: true,
            version: status.version,
            commit: status.commit,
            protocol_version: Some(status.protocol_version),
        }
    }

    fn of_this_program() -> Self {
        Self {
            reachable: false,
            version: VERSION.into(),
            commit: COMMIT.into(),
            protocol_version: None,
        }
    }
}

fn print(report: &Report, json: bool) -> Result<()> {
    let mut stdout = io::stdout().lock();
    if json {
        writeln!(stdout, "{}", serde_json::to_string_pretty(report)?)?;
        return Ok(());
    }
    writeln!(stdout, "Version: {} ({})", report.version, report.commit)?;
    if let Some(protocol_version) = report.protocol_version {
        writeln!(stdout, "Protocol version: {protocol_version}")?;
    }
    Ok(())
}
