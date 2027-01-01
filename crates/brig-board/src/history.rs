use brig_coordinator::{Change, Edited, EditedTask};
use brig_domain::{CoveredCommit, RiskLevel};

pub const TICKET: &str = "Ticket";
const NONE: &str = "none";

pub struct Entry {
    pub words: String,
    pub edits: Vec<FieldEdit>,
    pub commits: Vec<CoveredCommit>,
}

pub struct FieldEdit {
    pub field: &'static str,
    pub before: String,
    pub after: String,
}

pub fn entry_of(change: Change) -> Option<Entry> {
    let mut covered = Vec::new();
    let words = match change {
        Change::TaskEdited(edited) => {
            return Some(Entry {
                words: "Edited".into(),
                edits: edits_of(*edited),
                commits: Vec::new(),
            });
        }
        Change::TaskAdded { project, title, .. } => format!("Added to Project {project}: {title}"),
        Change::TaskCancelled { worker, reason, .. } => {
            let holder = worker.map_or(String::new(), |worker| format!(", held by {worker}"));
            format!("Cancelled{holder}{}", because(reason))
        }
        Change::TaskReleased { worker, reason, .. } => {
            format!("Released from {worker}{}", because(reason))
        }
        Change::TaskApproved {
            verdict_id,
            worker,
            commits,
            ..
        } => {
            covered.extend(commits);
            format!("Approved for Verdict {verdict_id}, held by {worker}")
        }
        Change::TaskSentBack {
            verdict_id, worker, ..
        } => format!("Sent back to {worker} for Verdict {verdict_id}"),
        Change::TaskRejected {
            verdict_id,
            worker,
            reason,
            ..
        } => format!(
            "Rejected for Verdict {verdict_id}, held by {worker}{}",
            because(reason)
        ),
        Change::FollowUpMarked {
            follow_up_id,
            became_task_id,
            ..
        } => {
            let became = became_task_id.map(|task| format!(": it became Task {task}"));
            let became = became.unwrap_or_default();
            format!("Marked Follow-up {follow_up_id} as dealt with{became}")
        }
        Change::FollowUpUnmarked { follow_up_id, .. } => {
            format!("Marked Follow-up {follow_up_id} as not dealt with")
        }
        Change::LeftoverDeleted { leftover_id, .. } => format!("Deleted Leftover {leftover_id}"),
        Change::GuidanceAdded { .. } => "Added guidance".into(),
        Change::WorkerRemoved { name, .. } => format!("Removed Worker {name}, which held it"),
        Change::ProjectCreated { .. }
        | Change::ProjectRenamed { .. }
        | Change::RepositoryAdded { .. }
        | Change::RepositoryEdited(_)
        | Change::RepositoryRemoved { .. }
        | Change::WatchedPathAdded { .. }
        | Change::WatchedPathRemoved { .. }
        | Change::DefaultWatchedPathSwitchedOff { .. }
        | Change::DefaultWatchedPathSwitchedOn { .. }
        | Change::WorkerRegistered { .. }
        | Change::WorkerConfirmed { .. } => return None,
    };
    Some(Entry {
        words,
        edits: Vec::new(),
        commits: covered,
    })
}

fn because(reason: Option<String>) -> String {
    reason.map_or(String::new(), |reason| format!(": {}", reason.trim_end()))
}

fn edits_of(edited: EditedTask) -> Vec<FieldEdit> {
    let or_none = |text: Option<String>| text.unwrap_or_else(|| NONE.into());
    let all_or_none = |ids: Vec<i64>| {
        let ids: Vec<_> = ids.iter().map(|id| format!("#{id}")).collect();
        if ids.is_empty() {
            NONE.into()
        } else {
            ids.join(", ")
        }
    };
    let yes_or_no = |is_so: bool| if is_so { "yes" } else { "no" }.to_owned();
    let level_or_none = |level: Option<RiskLevel>| level.map_or(NONE, RiskLevel::as_str).to_owned();
    [
        edit("Title", edited.title, |title| title),
        edit("Repository", edited.repository, or_none),
        edit(TICKET, edited.ticket, or_none),
        edit("Part of its Ticket", edited.is_part_of_ticket, yes_or_no),
        edit("Minimum Risk Level", edited.minimum_risk, level_or_none),
        edit("Priority", edited.priority, |priority| {
            priority.as_str().into()
        }),
        edit("Dependencies", edited.depends_on, all_or_none),
        edit("Description", edited.description, or_none),
    ]
    .into_iter()
    .flatten()
    .collect()
}

fn edit<T>(
    field: &'static str,
    edited: Option<Edited<T>>,
    in_words: impl Fn(T) -> String,
) -> Option<FieldEdit> {
    edited.map(|Edited { before, after }| FieldEdit {
        field,
        before: in_words(before),
        after: in_words(after),
    })
}

#[cfg(test)]
mod tests {
    use brig_domain::Priority;

    use super::*;

    fn words(change: Change) -> Option<String> {
        entry_of(change).map(|entry| entry.words)
    }

    #[test]
    fn each_change_to_a_task_is_put_in_words() {
        let (task_id, worker) = (7, || "ada".to_owned());
        let reason = || Some("Not now\n".to_owned());
        for (change, expected) in [
            (
                Change::TaskCancelled {
                    task_id,
                    worker: Some(worker()),
                    reason: reason(),
                },
                "Cancelled, held by ada: Not now",
            ),
            (
                Change::TaskReleased {
                    task_id,
                    worker: worker(),
                    reason: None,
                },
                "Released from ada",
            ),
            (
                Change::TaskSentBack {
                    task_id,
                    verdict_id: 3,
                    worker: worker(),
                    attachment_id: 4,
                },
                "Sent back to ada for Verdict 3",
            ),
            (
                Change::TaskRejected {
                    task_id,
                    verdict_id: 3,
                    worker: worker(),
                    reason: reason(),
                },
                "Rejected for Verdict 3, held by ada: Not now",
            ),
            (
                Change::FollowUpMarked {
                    follow_up_id: 5,
                    task_id,
                    became_task_id: Some(8),
                },
                "Marked Follow-up 5 as dealt with: it became Task 8",
            ),
            (
                Change::FollowUpUnmarked {
                    follow_up_id: 5,
                    task_id,
                },
                "Marked Follow-up 5 as not dealt with",
            ),
            (
                Change::LeftoverDeleted {
                    leftover_id: 6,
                    task_id,
                },
                "Deleted Leftover 6",
            ),
            (
                Change::GuidanceAdded {
                    task_id,
                    attachment_id: 4,
                },
                "Added guidance",
            ),
            (
                Change::WorkerRemoved {
                    name: worker(),
                    task_id: Some(task_id),
                },
                "Removed Worker ada, which held it",
            ),
        ] {
            assert_eq!(words(change).as_deref(), Some(expected));
        }
        assert_eq!(words(Change::WorkerConfirmed { name: worker() }), None);
    }

    #[test]
    fn an_edit_names_each_field_that_changed() {
        let edited = EditedTask {
            task_id: 7,
            ticket: Some(Edited {
                before: Some("ENG-1".into()),
                after: None,
            }),
            is_part_of_ticket: Some(Edited {
                before: true,
                after: false,
            }),
            minimum_risk: Some(Edited {
                before: None,
                after: Some(RiskLevel::High),
            }),
            priority: Some(Edited {
                before: Priority::Normal,
                after: Priority::High,
            }),
            depends_on: Some(Edited {
                before: vec![1, 2],
                after: vec![],
            }),
            ..EditedTask::default()
        };
        let entry = entry_of(Change::TaskEdited(Box::new(edited))).unwrap();
        let edits = entry.edits.into_iter();
        let edits: Vec<_> = edits
            .map(|edit| (edit.field, edit.before, edit.after))
            .collect();
        let expected = [
            ("Ticket", "ENG-1", "none"),
            ("Part of its Ticket", "yes", "no"),
            ("Minimum Risk Level", "none", "high"),
            ("Priority", "normal", "high"),
            ("Dependencies", "#1, #2", "none"),
        ];
        let expected = expected.map(|(field, before, after)| (field, before.into(), after.into()));
        assert_eq!(edits, expected);
    }
}
