use std::fmt;
use std::io::{self, Write};

use anyhow::{Result, anyhow};
use brig_coordinator::Paths;
use brig_domain::{Priority, RiskLevel};
use brig_proto::host::host_side_change;
use brig_proto::host::{
    self, DefaultWatchedPathSwitchedOff, DefaultWatchedPathSwitchedOn, Door, FollowUpMarked,
    FollowUpUnmarked, GetHistoryRequest, GetHistoryResponse, GuidanceAdded, HostSideChange,
    LeftoverDeleted, ProjectCreated, ProjectRenamed, RepositoryAdded, RepositoryEdited, TaskAdded,
    TaskApproved, TaskCancelled, TaskEdited, TaskRejected, TaskReleased, TaskSentBack, TextEdit,
    WatchedPathAdded, WatchedPathRemoved, WorkerConfirmed, WorkerRemoved,
};
use jiff::civil::Date;
use jiff::tz::TimeZone;
use serde::Serialize;

use crate::client::{CallError, call};
use crate::output::{local_time, print_json};
use crate::task::UNKNOWN;

const NONE: &str = "none";
const LONGEST_RECORD: usize = 64 * 1024 * 1024;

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
    TaskEdited(Box<EditedTask>),
    RepositoryAdded {
        name: String,
        path: String,
    },
    RepositoryEdited(Box<EditedRepository>),
    RepositoryRemoved {
        name: String,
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
    TaskApproved {
        task_id: i64,
        verdict_id: i64,
        worker: String,
        commits: Vec<ApprovedCommit>,
        #[serde(skip_serializing_if = "Option::is_none")]
        dropped_at_ms: Option<i64>,
    },
    TaskSentBack {
        task_id: i64,
        verdict_id: i64,
        worker: String,
        attachment_id: i64,
    },
    TaskRejected {
        task_id: i64,
        verdict_id: i64,
        worker: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        reason: Option<String>,
    },
    GuidanceAdded {
        task_id: i64,
        attachment_id: i64,
    },
    WatchedPathAdded {
        repository: String,
        pattern: String,
        label: String,
    },
    WatchedPathRemoved {
        repository: String,
        pattern: String,
        label: String,
    },
    DefaultWatchedPathSwitchedOff {
        repository: String,
        pattern: String,
    },
    DefaultWatchedPathSwitchedOn {
        repository: String,
        pattern: String,
    },
    WorkerRegistered {
        name: String,
    },
    WorkerConfirmed {
        name: String,
    },
    WorkerRemoved {
        name: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        task_id: Option<i64>,
    },
    FollowUpMarked {
        follow_up_id: i64,
        task_id: i64,
        #[serde(skip_serializing_if = "Option::is_none")]
        became_task_id: Option<i64>,
    },
    FollowUpUnmarked {
        follow_up_id: i64,
        task_id: i64,
    },
    LeftoverDeleted {
        leftover_id: i64,
        task_id: i64,
    },
    Unknown,
}

#[derive(Serialize)]
struct ApprovedCommit {
    change: String,
    commit: String,
}

#[derive(Serialize)]
struct EditedTask {
    task_id: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    title: Option<Edited<Option<String>>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    description: Option<Edited<Option<String>>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    ticket: Option<Edited<Option<String>>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    is_part_of_ticket: Option<Edited<bool>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    minimum_risk: Option<Edited<Option<&'static str>>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    priority: Option<Edited<&'static str>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    depends_on: Option<Edited<Vec<i64>>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    repository: Option<Edited<Option<String>>>,
}

#[derive(Serialize)]
struct EditedRepository {
    name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    path: Option<Edited<Option<String>>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    github: Option<Edited<Option<String>>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    kits: Option<Edited<Vec<String>>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    setup_script: Option<Edited<Option<String>>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    github_token_command: Option<Edited<Option<String>>>,
}

#[derive(Serialize)]
struct Edited<T> {
    before: T,
    after: T,
}

pub fn parse_date(text: &str) -> Result<Date, &'static str> {
    Date::strptime("%Y-%m-%d", text)
        .ok()
        .filter(|date| date.to_string() == text)
        .ok_or("a date is a year, a month and a day, such as 2026-12-29")
}

pub fn midnight_ms(date: Date) -> Result<i64> {
    let midnight = date.to_zoned_datetime(TimeZone::system())?;
    Ok(midnight.timestamp().as_millisecond())
}

pub fn show(paths: &Paths, since: Option<Date>, json: bool) -> Result<()> {
    let request = GetHistoryRequest {
        since_ms: since.map(midnight_ms).transpose()?,
        task_id: None,
    };
    let answer = read(paths, request).map_err(|error| match error {
        CallError::TooLong(_) => {
            anyhow!("the record is too long to show at once: start from a later day with `--since`")
        }
        error => error.into(),
    })?;
    print(answer, json)
}

pub fn show_task(paths: &Paths, id: i64, json: bool) -> Result<()> {
    let request = GetHistoryRequest {
        since_ms: None,
        task_id: Some(id),
    };
    let answer = read(paths, request)?;
    print(answer, json)
}

fn read(paths: &Paths, request: GetHistoryRequest) -> Result<GetHistoryResponse, CallError> {
    call(paths, async |client| {
        let client = client.clone();
        let mut client = client.max_decoding_message_size(LONGEST_RECORD);
        client.get_history(request).await
    })
}

fn print(answer: GetHistoryResponse, json: bool) -> Result<()> {
    let changes = answer.changes.into_iter().map(Entry::from).collect();
    let report = Report { changes };
    if json {
        return print_json(&report);
    }
    let mut stdout = io::stdout().lock();
    for Entry {
        at_ms,
        door,
        change,
    } in report.changes
    {
        let at = local_time(at_ms)?;
        write!(stdout, "{at}  {door:<6}  {change}")?;
        if let Change::TaskApproved {
            dropped_at_ms: Some(at_ms),
            ..
        } = change
        {
            let at = local_time(at_ms)?;
            write!(stdout, "; dropped at {at} by a later Move of its Worker")?;
        }
        writeln!(stdout)?;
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
    #[expect(
        clippy::too_many_lines,
        reason = "it is one arm for each kind of change"
    )]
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
            Some(Sent::RepositoryEdited(edited)) => Self::RepositoryEdited(Box::new(edited.into())),
            Some(Sent::RepositoryRemoved(sent)) => Self::RepositoryRemoved { name: sent.name },
            Some(Sent::WatchedPathAdded(WatchedPathAdded {
                repository,
                pattern,
                label,
            })) => Self::WatchedPathAdded {
                repository,
                pattern,
                label,
            },
            Some(Sent::WatchedPathRemoved(WatchedPathRemoved {
                repository,
                pattern,
                label,
            })) => Self::WatchedPathRemoved {
                repository,
                pattern,
                label,
            },
            Some(Sent::DefaultWatchedPathSwitchedOff(DefaultWatchedPathSwitchedOff {
                repository,
                pattern,
            })) => Self::DefaultWatchedPathSwitchedOff {
                repository,
                pattern,
            },
            Some(Sent::DefaultWatchedPathSwitchedOn(DefaultWatchedPathSwitchedOn {
                repository,
                pattern,
            })) => Self::DefaultWatchedPathSwitchedOn {
                repository,
                pattern,
            },
            Some(Sent::TaskEdited(edited)) => Self::TaskEdited(Box::new(edited.into())),
            Some(Sent::WorkerRegistered(sent)) => Self::WorkerRegistered { name: sent.name },
            Some(Sent::WorkerConfirmed(WorkerConfirmed { name })) => Self::WorkerConfirmed { name },
            Some(Sent::WorkerRemoved(WorkerRemoved { name, task_id })) => {
                Self::WorkerRemoved { name, task_id }
            }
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
            Some(Sent::TaskApproved(TaskApproved {
                task_id,
                verdict_id,
                worker,
                commits,
                dropped_at_ms,
            })) => Self::TaskApproved {
                task_id,
                verdict_id,
                worker,
                commits: commits.into_iter().map(Into::into).collect(),
                dropped_at_ms,
            },
            Some(Sent::TaskSentBack(TaskSentBack {
                task_id,
                verdict_id,
                worker,
                attachment_id,
            })) => Self::TaskSentBack {
                task_id,
                verdict_id,
                worker,
                attachment_id,
            },
            Some(Sent::TaskRejected(TaskRejected {
                task_id,
                verdict_id,
                worker,
                reason,
            })) => Self::TaskRejected {
                task_id,
                verdict_id,
                worker,
                reason,
            },
            Some(Sent::FollowUpMarked(FollowUpMarked {
                follow_up_id,
                task_id,
                became_task_id,
            })) => Self::FollowUpMarked {
                follow_up_id,
                task_id,
                became_task_id,
            },
            Some(Sent::FollowUpUnmarked(FollowUpUnmarked {
                follow_up_id,
                task_id,
            })) => Self::FollowUpUnmarked {
                follow_up_id,
                task_id,
            },
            Some(Sent::LeftoverDeleted(LeftoverDeleted {
                leftover_id,
                task_id,
            })) => Self::LeftoverDeleted {
                leftover_id,
                task_id,
            },
            Some(Sent::GuidanceAdded(GuidanceAdded {
                task_id,
                attachment_id,
            })) => Self::GuidanceAdded {
                task_id,
                attachment_id,
            },
            None => Self::Unknown,
        }
    }
}

impl From<host::ApprovedCommit> for ApprovedCommit {
    fn from(approved: host::ApprovedCommit) -> Self {
        Self {
            change: approved.change,
            commit: approved.commit,
        }
    }
}

impl fmt::Display for ApprovedCommit {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{} at {}", self.change, self.commit)
    }
}

impl From<TaskEdited> for EditedTask {
    fn from(sent: TaskEdited) -> Self {
        let level =
            |level: host::RiskLevel| RiskLevel::from_wire(level).map_or(UNKNOWN, RiskLevel::as_str);
        let priority = |priority| Priority::from_wire(priority).map_or(UNKNOWN, Priority::as_str);
        Self {
            task_id: sent.task_id,
            title: sent.title.map(Into::into),
            description: sent.description.map(Into::into),
            ticket: sent.ticket.map(Into::into),
            is_part_of_ticket: sent.is_part_of_ticket.map(|edit| Edited {
                before: edit.before,
                after: edit.after,
            }),
            minimum_risk: sent.minimum_risk.map(|edit| Edited {
                before: edit.before.map(|_| level(edit.before())),
                after: edit.after.map(|_| level(edit.after())),
            }),
            priority: sent.priority.map(|edit| Edited {
                before: priority(edit.before()),
                after: priority(edit.after()),
            }),
            depends_on: sent.depends_on.map(|edit| Edited {
                before: edit.before,
                after: edit.after,
            }),
            repository: sent.repository.map(Into::into),
        }
    }
}

impl From<RepositoryEdited> for EditedRepository {
    fn from(sent: RepositoryEdited) -> Self {
        Self {
            name: sent.name,
            path: sent.path.map(Into::into),
            github: sent.github.map(Into::into),
            kits: sent.kits.map(|edit| Edited {
                before: edit.before,
                after: edit.after,
            }),
            setup_script: sent.setup_script.map(Into::into),
            github_token_command: sent.github_token_command.map(Into::into),
        }
    }
}

impl From<TextEdit> for Edited<Option<String>> {
    fn from(TextEdit { before, after }: TextEdit) -> Self {
        Self { before, after }
    }
}

impl fmt::Display for EditedTask {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "edited Task {}", self.task_id)?;
        let or_none = |text: &Option<String>| text.as_deref().unwrap_or(NONE).to_owned();
        write_edit(formatter, "Title", self.title.as_ref(), or_none)?;
        write_edit(formatter, "Repository", self.repository.as_ref(), or_none)?;
        write_edit(formatter, "Ticket", self.ticket.as_ref(), or_none)?;
        let part_of = self.is_part_of_ticket.as_ref();
        write_edit(formatter, "Part of its Ticket", part_of, |&is_part| {
            if is_part { "yes" } else { "no" }.into()
        })?;
        let minimum_risk = self.minimum_risk.as_ref();
        write_edit(formatter, "Minimum Risk Level", minimum_risk, |word| {
            word.unwrap_or(NONE).into()
        })?;
        write_edit(formatter, "Priority", self.priority.as_ref(), |&word| {
            word.into()
        })?;
        let depends_on = self.depends_on.as_ref();
        write_edit(formatter, "Dependencies", depends_on, |ids| {
            all_or_none(ids)
        })?;
        write_edit(formatter, "Description", self.description.as_ref(), or_none)
    }
}

impl fmt::Display for EditedRepository {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "edited Repository {}", self.name)?;
        let or_none = |text: &Option<String>| text.as_deref().unwrap_or(NONE).to_owned();
        write_edit(formatter, "Path", self.path.as_ref(), or_none)?;
        write_edit(formatter, "On github.com", self.github.as_ref(), |github| {
            github.as_deref().unwrap_or("no").into()
        })?;
        write_edit(formatter, "Kits", self.kits.as_ref(), |kits| {
            all_or_none(kits)
        })?;
        let setup_script = self.setup_script.as_ref();
        write_edit(formatter, "Setup script", setup_script, or_none)?;
        let command = self.github_token_command.as_ref();
        write_edit(formatter, "GitHub token command", command, or_none)
    }
}

fn all_or_none(all: &[impl ToString]) -> String {
    if all.is_empty() {
        return NONE.into();
    }
    let all: Vec<_> = all.iter().map(ToString::to_string).collect();
    all.join(", ")
}

fn write_edit<T>(
    formatter: &mut fmt::Formatter<'_>,
    name: &str,
    edit: Option<&Edited<T>>,
    in_words: impl Fn(&T) -> String,
) -> fmt::Result {
    let Some(Edited { before, after }) = edit else {
        return Ok(());
    };
    for (when, value) in [("before", before), ("after", after)] {
        write!(formatter, "\n  {name} {when}:")?;
        let value = in_words(value);
        let value = value.trim_end();
        if value.contains('\n') {
            for line in value.lines() {
                write!(formatter, "\n    {line}")?;
            }
        } else {
            write!(formatter, " {value}")?;
        }
    }
    Ok(())
}

impl fmt::Display for Change {
    #[expect(
        clippy::too_many_lines,
        reason = "it is one arm for each kind of change"
    )]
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
            Self::TaskEdited(edited) => edited.fmt(formatter),
            Self::RepositoryAdded { name, path } => {
                write!(formatter, "registered Repository {name} at {path}")
            }
            Self::RepositoryEdited(edited) => edited.fmt(formatter),
            Self::RepositoryRemoved { name } => write!(formatter, "removed Repository {name}"),
            Self::WatchedPathAdded {
                repository,
                pattern,
                label,
            } => write!(
                formatter,
                "added Watched Path {pattern} to Repository {repository}: {label}"
            ),
            Self::WatchedPathRemoved {
                repository,
                pattern,
                label,
            } => write!(
                formatter,
                "removed Watched Path {pattern} from Repository {repository}: {label}"
            ),
            Self::DefaultWatchedPathSwitchedOff {
                repository,
                pattern,
            } => write!(
                formatter,
                "switched off default Watched Path {pattern} for Repository {repository}"
            ),
            Self::DefaultWatchedPathSwitchedOn {
                repository,
                pattern,
            } => write!(
                formatter,
                "switched on default Watched Path {pattern} for Repository {repository}"
            ),
            Self::WorkerRegistered { name } => write!(formatter, "registered Worker {name}"),
            Self::WorkerConfirmed { name } => write!(formatter, "confirmed Worker {name}"),
            Self::WorkerRemoved { name, task_id } => {
                write!(formatter, "removed Worker {name}")?;
                match task_id {
                    Some(task) => write!(formatter, ", which held Task {task}"),
                    None => Ok(()),
                }
            }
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
            Self::TaskApproved {
                task_id,
                verdict_id,
                worker,
                commits,
                ..
            } => {
                let commits: Vec<_> = commits.iter().map(ToString::to_string).collect();
                write!(
                    formatter,
                    "approved Task {task_id}, held by {worker}, for Verdict {verdict_id}: {}",
                    commits.join(", ")
                )
            }
            Self::TaskSentBack {
                task_id,
                verdict_id,
                worker,
                attachment_id,
            } => write!(
                formatter,
                "sent Task {task_id} back to {worker} for Verdict {verdict_id}: \
                 Attachment {attachment_id}"
            ),
            Self::TaskRejected {
                task_id,
                verdict_id,
                worker,
                reason,
            } => {
                write!(
                    formatter,
                    "rejected Task {task_id}, held by {worker}, for Verdict {verdict_id}"
                )?;
                write_reason(formatter, reason.as_deref())
            }
            Self::FollowUpMarked {
                follow_up_id,
                task_id,
                became_task_id,
            } => {
                let became = became_task_id.map(|task| format!(": it became Task {task}"));
                write!(
                    formatter,
                    "marked Follow-up {follow_up_id} on Task {task_id} as dealt with{}",
                    became.unwrap_or_default()
                )
            }
            Self::FollowUpUnmarked {
                follow_up_id,
                task_id,
            } => write!(
                formatter,
                "marked Follow-up {follow_up_id} on Task {task_id} as not dealt with"
            ),
            Self::LeftoverDeleted {
                leftover_id,
                task_id,
            } => write!(
                formatter,
                "deleted Leftover {leftover_id} of Task {task_id}"
            ),
            Self::GuidanceAdded {
                task_id,
                attachment_id,
            } => write!(
                formatter,
                "added guidance to Task {task_id}: Attachment {attachment_id}"
            ),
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
