use std::fmt::Write as _;
use std::io::{self, Write};

use anyhow::Result;
use brig_coordinator::Paths;
use brig_domain::{RefusalGroup, RefusalRowKind};
use brig_proto::host::{self, ListRefusalsRequest};
use jiff::Timestamp;
use jiff::tz::TimeZone;
use serde::Serialize;

use crate::client::call;
use crate::output::print_json;
use crate::task::{UNKNOWN, widest};

#[derive(Serialize)]
struct Report {
    refusals: Vec<Row>,
}

#[derive(Serialize)]
struct Row {
    worker: String,
    group: &'static str,
    kind: &'static str,
    count: u64,
    first_at_ms: i64,
    last_at_ms: i64,
    is_seen: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    call: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    reason: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    task_id: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    field: Option<String>,
}

pub fn list(paths: &Paths, json: bool) -> Result<()> {
    let answer = call(paths, async |client| {
        client.list_refusals(ListRefusalsRequest {}).await
    })?;
    let refusals = answer.rows.into_iter().map(Row::from).collect();
    let report = Report { refusals };
    if json {
        return print_json(&report);
    }
    let rows = report.refusals;
    let worker_width = widest(rows.iter().map(|row| &row.worker));
    let group_width = widest(rows.iter().map(|row| row.group));
    let kind_width = widest(rows.iter().map(|row| row.kind));
    let count_width = widest(rows.iter().map(|row| row.count.to_string()));
    let time_zone = TimeZone::system();
    let mut stdout = io::stdout().lock();
    for row in rows {
        let Row {
            worker,
            group,
            kind,
            count,
            ..
        } = &row;
        let first = in_the_time_zone(row.first_at_ms, &time_zone)?;
        let last = in_the_time_zone(row.last_at_ms, &time_zone)?;
        let line = format!(
            "{worker:<worker_width$}  {group:<group_width$}  {kind:<kind_width$}  \
             {count:>count_width$}  {first}  {last}  {}",
            row.detail()
        );
        writeln!(stdout, "{}", line.trim_end())?;
    }
    Ok(())
}

fn in_the_time_zone(milliseconds: i64, time_zone: &TimeZone) -> Result<String> {
    let at = Timestamp::from_millisecond(milliseconds)?.to_zoned_datetime(time_zone.clone());
    Ok(at.strftime("%Y-%m-%d %H:%M:%S").to_string())
}

impl Row {
    fn detail(&self) -> String {
        let field = self.field.as_ref().map(|field| format!("`{field}`"));
        let parts: Vec<&str> = [&self.call, &self.reason, &field]
            .into_iter()
            .filter_map(Option::as_deref)
            .collect();
        let mut detail = parts.join(": ");
        if let Some(task) = self.task_id {
            let _ = write!(detail, " (Task {task})");
        }
        detail
    }
}

impl From<host::RefusalRow> for Row {
    fn from(row: host::RefusalRow) -> Self {
        Self {
            group: RefusalGroup::from_wire(row.group()).map_or(UNKNOWN, RefusalGroup::as_str),
            kind: RefusalRowKind::from_wire(row.kind()).map_or(UNKNOWN, RefusalRowKind::as_str),
            worker: row.worker,
            count: row.count,
            first_at_ms: row.first_at_ms,
            last_at_ms: row.last_at_ms,
            is_seen: row.is_seen,
            call: row.call,
            reason: row.reason,
            task_id: row.task_id,
            field: row.field,
        }
    }
}
