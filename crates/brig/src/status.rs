use std::io::{self, Write};
use std::time::Duration;

use anyhow::Result;
use brig_coordinator::{COMMIT, Paths, VERSION};
use brig_domain::in_words;
use brig_proto::host::{GetStatusRequest, GetStatusResponse};
use serde::Serialize;

use crate::client::{CallError, call};
use crate::output::print_json;
use crate::skill::LeadSkills;

#[derive(Serialize)]
struct Report {
    reachable: bool,
    version: String,
    commit: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    protocol_version: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    uptime_ms: Option<u64>,
    lead_skills: LeadSkills,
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
            lead_skills: LeadSkills::installed(),
        }
    }

    fn of_this_program() -> Self {
        Self {
            reachable: false,
            version: VERSION.into(),
            commit: COMMIT.into(),
            protocol_version: None,
            uptime_ms: None,
            lead_skills: LeadSkills::installed(),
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
        writeln!(
            stdout,
            "Up for: {}",
            in_words(Duration::from_millis(uptime_ms))
        )?;
    }
    writeln!(stdout, "Lead's skills: {}", report.lead_skills.in_words())?;
    Ok(())
}
