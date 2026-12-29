use std::io::{self, Write};

use anyhow::Result;
use brig_coordinator::{COMMIT, Paths, VERSION};
use brig_proto::host::{GetStatusRequest, GetStatusResponse};
use serde::Serialize;

use crate::client::{CallError, call};
use crate::output::print_json;

#[derive(Serialize)]
struct Report {
    reachable: bool,
    version: String,
    commit: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    protocol_version: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    uptime_ms: Option<u64>,
}

pub fn show(paths: &Paths, json: bool) -> Result<()> {
    match call(paths, async |client| {
        client.get_status(GetStatusRequest {}).await
    }) {
        Ok(status) => print(&Report::of_the_coordinator(status), json),
        Err(error @ CallError::Refused(_)) => Err(error.into()),
        Err(error) => {
            let _ = print(&Report::of_this_program(), json);
            Err(error.into())
        }
    }
}

impl Report {
    fn of_the_coordinator(status: GetStatusResponse) -> Self {
        Self {
            reachable: true,
            version: status.version,
            commit: status.commit,
            protocol_version: Some(status.protocol_version),
            uptime_ms: status.uptime_ms,
        }
    }

    fn of_this_program() -> Self {
        Self {
            reachable: false,
            version: VERSION.into(),
            commit: COMMIT.into(),
            protocol_version: None,
            uptime_ms: None,
        }
    }
}

fn print(report: &Report, json: bool) -> Result<()> {
    if json {
        return print_json(report);
    }
    let mut stdout = io::stdout().lock();
    writeln!(stdout, "Version: {} ({})", report.version, report.commit)?;
    if let Some(protocol_version) = report.protocol_version {
        writeln!(stdout, "Protocol version: {protocol_version}")?;
    }
    if let Some(uptime_ms) = report.uptime_ms {
        writeln!(stdout, "Up for: {}", in_words(uptime_ms))?;
    }
    Ok(())
}

fn in_words(milliseconds: u64) -> String {
    let seconds = milliseconds / 1000;
    let parts: Vec<String> = [
        (seconds / 86_400, "d"),
        (seconds / 3_600 % 24, "h"),
        (seconds / 60 % 60, "m"),
        (seconds % 60, "s"),
    ]
    .into_iter()
    .filter(|(amount, _)| *amount > 0)
    .map(|(amount, unit)| format!("{amount}{unit}"))
    .collect();
    if parts.is_empty() {
        "0s".into()
    } else {
        parts.join(" ")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_uptime_leaves_out_the_units_that_are_nothing() {
        for (milliseconds, words) in [
            (999, "0s"),
            (59_999, "59s"),
            (60_000, "1m"),
            (5_403_000, "1h 30m 3s"),
            (266_400_000, "3d 2h"),
        ] {
            assert_eq!(in_words(milliseconds), words);
        }
    }
}
