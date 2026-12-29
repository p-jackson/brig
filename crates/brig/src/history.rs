use std::fmt;
use std::io::{self, Write};

use anyhow::{Result, anyhow};
use brig_coordinator::Paths;
use brig_proto::host::host_side_change;
use brig_proto::host::{
    Door, GetHistoryRequest, GetHistoryResponse, HostSideChange, ProjectCreated, ProjectRenamed,
    RepositoryAdded, TaskAdded, TaskCancelled, TaskReleased, WorkerConfirmed, WorkerRegistered,
    WorkerRemoved,
};
use jiff::Timestamp;
use jiff::civil::Date;
use jiff::tz::TimeZone;
use serde::Serialize;

use crate::client::{CallError, call};
use crate::output::print_json;

#[derive(Serialize)]
struct Report {
    changes: Vec<Entry>,
}

#[derive(Serialize)]
struct Entry {
    at_ms: i64,
    door: &'static str,
    #[serde(flatten)]
    change: Change,
}

#[derive(Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum Change {
    ProjectCreated {
        name: String,
    },
    ProjectRenamed {
        old_name: String,
        new_name: String,
    },
    TaskAdded {
        task_id: i64,
        project: String,
        title: String,
    },
    RepositoryAdded {
        name: String,
        path: String,
    },
    TaskCancelled {
        task_id: i64,
        #[serde(skip_serializing_if = "Option::is_none")]
        worker: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        reason: Option<String>,
    },
    TaskReleased {
        task_id: i64,
        worker: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        reason: Option<String>,
    },
    WorkerRegistered {
        name: String,
    },
    WorkerConfirmed {
        name: String,
    },
    WorkerRemoved {
        name: String,
    },
    Unknown,
}

pub fn parse_date(text: &str) -> Result<Date, &'static str> {
    Date::strptime("%Y-%m-%d", text)
        .ok()
        .filter(|date| date.to_string() == text)
        .ok_or("a date is a year, a month and a day, such as 2026-12-29")
}

pub fn show(paths: &Paths, since: Option<Date>, json: bool) -> Result<()> {
    let since_ms = since
        .map(|date| date.to_zoned_datetime(TimeZone::system()))
        .transpose()?
        .map(|midnight| midnight.timestamp().as_millisecond());
    let request = GetHistoryRequest {
        since_ms,
        task_id: None,
    };
    let answer = call(paths, async |client| client.get_history(request).await).map_err(
        |error| match error {
            CallError::TooLong(_) => anyhow!(
                "the record is too long to show at once: start from a later day with `--since`"
            ),
            error => error.into(),
        },
    )?;
    print(answer, json)
}

pub fn show_task(paths: &Paths, id: i64, json: bool) -> Result<()> {
    let request = GetHistoryRequest {
        since_ms: None,
        task_id: Some(id),
    };
    let answer = call(paths, async |client| client.get_history(request).await)?;
    print(answer, json)
}

fn print(answer: GetHistoryResponse, json: bool) -> Result<()> {
    let changes = answer.changes.into_iter().map(Entry::from).collect();
    let report = Report { changes };
    if json {
        return print_json(&report);
    }
    let time_zone = TimeZone::system();
    let mut stdout = io::stdout().lock();
    for Entry {
        at_ms,
        door,
        change,
    } in report.changes
    {
        let at = Timestamp::from_millisecond(at_ms)?.to_zoned_datetime(time_zone.clone());
        let at = at.strftime("%Y-%m-%d %H:%M:%S");
        writeln!(stdout, "{at}  {door:<6}  {change}")?;
    }
    Ok(())
}

impl From<HostSideChange> for Entry {
    fn from(entry: HostSideChange) -> Self {
        let door = match entry.door() {
            Door::Board => "board",
            Door::Socket => "socket",
            Door::Unspecified => "unknown",
        };
        Self {
            at_ms: entry.at_ms,
            door,
            change: entry.change.into(),
        }
    }
}

impl From<Option<host_side_change::Change>> for Change {
    fn from(change: Option<host_side_change::Change>) -> Self {
        use host_side_change::Change as Sent;
        match change {
            Some(Sent::ProjectCreated(ProjectCreated { name })) => Self::ProjectCreated { name },
            Some(Sent::ProjectRenamed(ProjectRenamed { old_name, new_name })) => {
                Self::ProjectRenamed { old_name, new_name }
            }
            Some(Sent::TaskAdded(TaskAdded {
                task_id,
                project,
                title,
            })) => Self::TaskAdded {
                task_id,
                project,
                title,
            },
            Some(Sent::RepositoryAdded(RepositoryAdded { name, path })) => {
                Self::RepositoryAdded { name, path }
            }
            Some(Sent::WorkerRegistered(WorkerRegistered { name })) => {
                Self::WorkerRegistered { name }
            }
            Some(Sent::WorkerConfirmed(WorkerConfirmed { name })) => Self::WorkerConfirmed { name },
            Some(Sent::WorkerRemoved(WorkerRemoved { name })) => Self::WorkerRemoved { name },
            Some(Sent::TaskCancelled(TaskCancelled {
                task_id,
                worker,
                reason,
            })) => Self::TaskCancelled {
                task_id,
                worker,
                reason,
            },
            Some(Sent::TaskReleased(TaskReleased {
                task_id,
                worker,
                reason,
            })) => Self::TaskReleased {
                task_id,
                worker,
                reason,
            },
            None => Self::Unknown,
        }
    }
}

impl fmt::Display for Change {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::ProjectCreated { name } => write!(formatter, "created Project {name}"),
            Self::ProjectRenamed { old_name, new_name } => {
                write!(formatter, "renamed Project {old_name} to {new_name}")
            }
            Self::TaskAdded {
                task_id,
                project,
                title,
            } => write!(
                formatter,
                "added Task {task_id} to Project {project}: {title}"
            ),
            Self::RepositoryAdded { name, path } => {
                write!(formatter, "registered Repository {name} at {path}")
            }
            Self::WorkerRegistered { name } => write!(formatter, "registered Worker {name}"),
            Self::WorkerConfirmed { name } => write!(formatter, "confirmed Worker {name}"),
            Self::WorkerRemoved { name } => write!(formatter, "removed Worker {name}"),
            Self::TaskCancelled {
                task_id,
                worker,
                reason,
            } => {
                write!(formatter, "cancelled Task {task_id}")?;
                if let Some(worker) = worker {
                    write!(formatter, ", held by {worker}")?;
                }
                write_reason(formatter, reason.as_deref())
            }
            Self::TaskReleased {
                task_id,
                worker,
                reason,
            } => {
                write!(formatter, "released Task {task_id} from {worker}")?;
                write_reason(formatter, reason.as_deref())
            }
            Self::Unknown => write!(formatter, "a change this version of brig does not know"),
        }
    }
}

fn write_reason(formatter: &mut fmt::Formatter<'_>, reason: Option<&str>) -> fmt::Result {
    let Some(reason) = reason else {
        return Ok(());
    };
    let words: Vec<_> = reason.split_whitespace().collect();
    write!(formatter, ": {}", words.join(" "))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_change_from_a_newer_coordinator_is_still_shown() {
        let entry = Entry::from(HostSideChange {
            at_ms: 0,
            door: 99,
            change: None,
        });
        assert_eq!(entry.door, "unknown");
        assert_eq!(
            entry.change.to_string(),
            "a change this version of brig does not know"
        );
    }
}
