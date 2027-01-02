use std::io::{self, Write};
use std::time::Duration;

use anyhow::{Result, bail};
use brig_coordinator::{COMMIT, Paths, VERSION};
use brig_domain::in_words;
use brig_proto::host::{AlertCommandStanding, GetStatusRequest, GetStatusResponse};
use serde::Serialize;

use crate::client::{CallError, call};
use crate::needs_you::{Counts, NeedsYou};
use crate::output::print_json;
use crate::skill::LeadSkills;

const NOT_SAID: &str = "\
Needs you: not known, because the running Coordinator is of an older build: restart it";

#[derive(Serialize)]
struct Report {
    reachable: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    needs_you: Option<NeedsYou>,
    #[serde(skip_serializing_if = "Option::is_none")]
    needs_you_failure: Option<String>,
    version: String,
    commit: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    protocol_version: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    uptime_ms: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    alert_command: Option<AlertCommand>,
    #[serde(skip_serializing_if = "Option::is_none")]
    alert_failure: Option<String>,
    lead_skills: LeadSkills,
    #[serde(skip_serializing_if = "Option::is_none")]
    counts: Option<Counts>,
}

#[derive(Serialize)]
#[serde(rename_all = "snake_case")]
enum AlertCommand {
    Off,
    NotRun,
    Worked,
    Failed,
}

pub fn show(paths: &Paths, json: bool) -> Result<()> {
    let lead_skills = LeadSkills::installed();
    match call(paths, async |client| {
        client.get_status(GetStatusRequest {}).await
    }) {
        Ok(status) => {
            let report = Report::of_the_coordinator(status, lead_skills);
            print(&report, json)?;
            match report.needs_you_failure {
                Some(failure) => bail!("the Coordinator {failure}"),
                None => Ok(()),
            }
        }
        Err(error @ CallError::Refused(_)) => Err(error.into()),
        Err(error) => {
            let _ = print(&Report::of_this_program(lead_skills), json);
            Err(error.into())
        }
    }
}

impl Report {
    fn of_the_coordinator(status: GetStatusResponse, lead_skills: LeadSkills) -> Self {
        let alert_command = match status.alert_command() {
            AlertCommandStanding::Unspecified => None,
            AlertCommandStanding::Off => Some(AlertCommand::Off),
            AlertCommandStanding::NotRun => Some(AlertCommand::NotRun),
            AlertCommandStanding::Worked => Some(AlertCommand::Worked),
            AlertCommandStanding::Failed => Some(AlertCommand::Failed),
        };
        Self {
            reachable: true,
            alert_command,
            alert_failure: status.alert_failure,
            version: status.version,
            commit: status.commit,
            protocol_version: Some(status.protocol_version),
            uptime_ms: status.uptime_ms,
            lead_skills,
            needs_you: status.needs_you.map(Into::into),
            needs_you_failure: status.needs_you_failure,
            counts: status.counts.map(Into::into),
        }
    }

    fn of_this_program(lead_skills: LeadSkills) -> Self {
        Self {
            reachable: false,
            version: VERSION.into(),
            commit: COMMIT.into(),
            protocol_version: None,
            uptime_ms: None,
            alert_command: None,
            alert_failure: None,
            lead_skills,
            needs_you: None,
            needs_you_failure: None,
            counts: None,
        }
    }
}

impl AlertCommand {
    fn in_words(&self, failure: Option<&str>) -> String {
        match self {
            Self::Off => "off: `alert_command` in the configuration file is empty".into(),
            Self::NotRun => {
                "none sent since the Coordinator started: `brig alert test` sends a sample".into()
            }
            Self::Worked => "the command worked when it last ran".into(),
            Self::Failed => {
                let failure = failure.unwrap_or("for a reason it does not give");
                format!("the command failed when it last ran: {failure}")
            }
        }
    }
}

fn print(report: &Report, json: bool) -> Result<()> {
    if json {
        return print_json(report);
    }
    let mut stdout = io::stdout().lock();
    let failure = report.needs_you_failure.as_deref();
    match (&report.needs_you, failure) {
        (Some(needs_you), _) => {
            needs_you.write(&mut stdout, failure)?;
            writeln!(stdout)?;
        }
        (None, Some(failure)) => writeln!(
            stdout,
            "Needs you: not known, because the Coordinator {failure}\n"
        )?,
        (None, None) if report.reachable => writeln!(stdout, "{NOT_SAID}\n")?,
        (None, None) => {}
    }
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
    if let Some(alert_command) = &report.alert_command {
        let words = alert_command.in_words(report.alert_failure.as_deref());
        writeln!(stdout, "Alerts: {words}")?;
    }
    writeln!(stdout, "Lead's skills: {}", report.lead_skills.in_words())?;
    if let Some(counts) = &report.counts {
        counts.write(&mut stdout)?;
    }
    Ok(())
}
