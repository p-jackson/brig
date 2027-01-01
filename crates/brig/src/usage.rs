use std::borrow::Cow;
use std::io::{self, Write};

use anyhow::Result;
use brig_coordinator::Paths;
use brig_domain::UsagePlace;
use brig_proto::host::{DroppedUsage, ListUsageRequest, UsageRow};
use clap::Args;
use jiff::Timestamp;
use jiff::civil::Date;

use crate::client::call;
use crate::history;
use crate::output::{local_time, warn};
use crate::task::UNKNOWN;

const MICROS_IN_ONE: u64 = 1_000_000;
const COLUMNS: [&str; 26] = [
    "worker",
    "worker_id",
    "requested_at",
    "arrived_at",
    "session_id",
    "request_id",
    "model",
    "effort",
    "speed",
    "source",
    "skill_name",
    "agent_name",
    "input_tokens",
    "output_tokens",
    "cache_read_tokens",
    "cache_write_tokens",
    "duration_ms",
    "list_price_estimate_usd",
    "project",
    "task",
    "repository",
    "stage",
    "change",
    "round",
    "brig_worker_version",
    "kit_hash",
];

#[derive(Args)]
pub struct Filter {
    #[arg(long, value_name = "NAME")]
    #[arg(help = "Only the requests made for the Tasks of this Project")]
    project: Option<String>,
    #[arg(long, value_name = "ID", help = "Only the requests made for this Task")]
    task: Option<i64>,
    #[arg(long, value_name = "DATE", value_parser = history::parse_date)]
    #[arg(help = "Start from the requests of this day, such as 2026-12-29")]
    since: Option<Date>,
    #[arg(long, value_name = "DATE", value_parser = history::parse_date)]
    #[arg(help = "End with the requests of this day, which are still in it")]
    until: Option<Date>,
}

impl Filter {
    const fn leaves_something_out(&self) -> bool {
        self.project.is_some()
            || self.task.is_some()
            || self.since.is_some()
            || self.until.is_some()
    }
}

pub fn export(paths: &Paths, filter: &Filter) -> Result<()> {
    let day_after = filter.until.and_then(|date| date.tomorrow().ok());
    let mut request = ListUsageRequest {
        after_id: None,
        since_ms: filter.since.map(history::midnight_ms).transpose()?,
        until_ms: day_after.map(history::midnight_ms).transpose()?,
        project: filter.project.clone(),
        task_id: filter.task,
    };
    let next = |request: &ListUsageRequest| {
        call(paths, async |client| {
            client.list_usage(request.clone()).await
        })
    };
    let mut page = next(&request)?;
    let mut stdout = io::stdout().lock();
    writeln!(stdout, "{}", COLUMNS.join(","))?;
    while let Some(last) = page.rows.last() {
        request.after_id = Some(last.id);
        for row in &page.rows {
            writeln!(stdout, "{}", line(row)?)?;
        }
        page = next(&request)?;
    }
    let mut dropped = page.dropped.iter();
    dropped.try_for_each(|dropped| warn_of(dropped, filter))
}

fn warn_of(dropped: &DroppedUsage, filter: &Filter) -> Result<()> {
    let requests = match dropped.count {
        1 => "1 request".to_owned(),
        count => format!("{count} requests"),
    };
    let of_everything = if filter.leaves_something_out() {
        ", counted over all it ever sent and not only what was asked for"
    } else {
        ""
    };
    warn(&format!(
        "in all, {requests} of Worker {} could not be kept because of {}: they came in from {} to \
         {}{of_everything}",
        dropped.worker,
        dropped.failed,
        local_time(dropped.first_at_ms)?,
        local_time(dropped.last_at_ms)?
    ));
    Ok(())
}

pub fn in_dollars(micros: u64) -> String {
    format!("{}.{:06}", micros / MICROS_IN_ONE, micros % MICROS_IN_ONE)
}

fn line(row: &UsageRow) -> Result<String> {
    let place = UsagePlace::from_wire(row.place());
    let cells = [
        row.worker.clone(),
        row.worker_id.to_string(),
        in_utc(row.requested_at_ms)?,
        in_utc(row.arrived_at_ms)?,
        row.session_id.clone(),
        row.request_id.clone(),
        row.model.clone(),
        row.effort.clone().unwrap_or_default(),
        row.speed.clone(),
        row.source.clone(),
        row.skill_name.clone().unwrap_or_default(),
        row.agent_name.clone().unwrap_or_default(),
        row.input_tokens.to_string(),
        row.output_tokens.to_string(),
        row.cache_read_tokens.to_string(),
        row.cache_write_tokens.to_string(),
        row.duration_ms.to_string(),
        in_dollars(row.estimate_usd_micros.into()),
        row.project.clone().unwrap_or_default(),
        row.task_id.map_or_else(String::new, |id| id.to_string()),
        row.repository.clone().unwrap_or_default(),
        place.map_or(UNKNOWN, UsagePlace::as_str).to_owned(),
        row.change.clone().unwrap_or_default(),
        row.round
            .map_or_else(String::new, |round| round.to_string()),
        row.brig_worker_version.clone(),
        row.kit_hash.clone(),
    ];
    let cells: Vec<_> = cells.iter().map(|text| cell(text)).collect();
    Ok(cells.join(","))
}

fn in_utc(at_ms: i64) -> Result<String> {
    Ok(format!("{:.3}", Timestamp::from_millisecond(at_ms)?))
}

fn cell(text: &str) -> Cow<'_, str> {
    let text = if text.starts_with(['=', '+', '-', '@', '\t', '\r']) {
        Cow::from(format!("'{text}"))
    } else {
        Cow::from(text)
    };
    if text.contains([',', '"', '\n', '\r']) {
        format!("\"{}\"", text.replace('"', "\"\"")).into()
    } else {
        text
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_cell_is_quoted_when_it_has_to_be_and_is_never_a_formula() {
        for (text, expected) in [
            ("", ""),
            ("agent:builtin:Explore", "agent:builtin:Explore"),
            ("claude[1m]", "claude[1m]"),
            ("a,b", "\"a,b\""),
            ("say \"hi\"", "\"say \"\"hi\"\"\""),
            ("two\nlines", "\"two\nlines\""),
            ("-A1:A9", "'-A1:A9"),
            ("=1", "'=1"),
            ("+1", "'+1"),
            ("@a,b", "\"'@a,b\""),
            ("a-1", "a-1"),
        ] {
            assert_eq!(cell(text), expected);
        }
    }
}
