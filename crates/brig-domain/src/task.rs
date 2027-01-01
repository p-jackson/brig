use std::collections::BTreeSet;
use std::fmt;
use std::ops::RangeInclusive;

use brig_proto::host::{self, ListTasksRequest};
use serde::{Deserialize, Serialize};

use crate::ticket::{NotATicket, Ticket};
use crate::words::words;
use crate::{AttachmentId, Malformed, Progress, ProjectName, RepositoryName, TaskKey};

pub const LONGEST_TITLE: usize = 200;
/// The most bytes the description of a Task may hold.
pub const LONGEST_DESCRIPTION: usize = 64 * 1024;
const MOST_DEPENDENCIES: usize = 50;

/// The number of a Task, which no other Task has in any Project.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct TaskId(pub i64);

impl fmt::Display for TaskId {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(formatter)
    }
}

/// The number of a Claim, which no other Claim has on any Task.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ClaimId(pub i64);

impl fmt::Display for ClaimId {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(formatter)
    }
}

/// What a Task is expected to produce.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TaskKind {
    /// One pull request or a stack of them.
    PullRequest,
    /// A written report.
    Report,
}

words!(TaskKind {
    PullRequest = "pull-request",
    Report = "report",
});

/// How soon a Task is handed out, compared with others. The greatest is handed out first.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Priority {
    /// After every other.
    Low,
    /// What a Task has unless told otherwise.
    #[default]
    Normal,
    /// Before every other.
    High,
}

words!(Priority {
    Low = "low",
    Normal = "normal",
    High = "high",
});

/// How much could go wrong with a Change. The greatest is the riskiest.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum RiskLevel {
    /// Little.
    Low,
    /// Something.
    Medium,
    /// A lot.
    High,
}

words!(RiskLevel {
    Low = "low",
    Medium = "medium",
    High = "high",
});

/// Where a Task stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TaskState {
    /// Unclaimed, and it depends on a Task that is not complete.
    Blocked,
    /// Unclaimed, with nothing in its way.
    Ready,
    /// A Worker holds it.
    Claimed,
    /// A Worker holds it, and its Verdict asks for the Operator's review.
    WaitingForReview,
    /// It produced what it was expected to.
    Complete,
    /// The host side ended it for good.
    Cancelled,
}

words!(TaskState {
    Blocked = "blocked",
    Ready = "ready",
    Claimed = "claimed",
    WaitingForReview = "waiting-for-review",
    Complete = "complete",
    Cancelled = "cancelled",
});

/// How a Task ended, which is final.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TaskEnd {
    /// It produced what it was expected to.
    Complete,
    /// The host side ended it.
    Cancelled,
}

impl TaskState {
    /// Works the state out. Nothing else does, so every door shows the same one.
    #[must_use]
    pub fn of(
        end: Option<TaskEnd>,
        claimed: Option<&Progress>,
        has_incomplete_dependency: bool,
    ) -> Self {
        match end {
            Some(TaskEnd::Complete) => Self::Complete,
            Some(TaskEnd::Cancelled) => Self::Cancelled,
            None => match claimed {
                Some(progress) if progress.waits_for_review() => Self::WaitingForReview,
                Some(_) => Self::Claimed,
                None if has_incomplete_dependency => Self::Blocked,
                None => Self::Ready,
            },
        }
    }
}

/// A Task to add. Only the checked conversion makes one.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct NewTask {
    /// What the other Tasks of its call know it by.
    pub key: Option<TaskKey>,
    /// The Project it belongs to.
    pub project: ProjectName,
    /// What it is expected to produce.
    pub kind: TaskKind,
    /// The Repository it must be worked in, which a pull-request Task always has.
    pub repository: Option<RepositoryName>,
    /// One line.
    pub title: String,
    /// What to do, which a Task with no Ticket always has.
    pub description: Option<String>,
    /// A Ticket's identifier.
    pub ticket: Option<String>,
    /// Whether it is only part of its Ticket.
    pub is_part_of_ticket: bool,
    /// The least Risk Level any of its Changes may have.
    pub minimum_risk: Option<RiskLevel>,
    /// How soon it is handed out.
    pub priority: Priority,
    /// The Tasks it depends on that are there already.
    pub depends_on: BTreeSet<TaskId>,
    /// The keys of the Tasks of its call that it depends on.
    pub depends_on_keys: BTreeSet<TaskKey>,
    /// The Follow-up it comes from.
    pub follow_up: Option<AttachmentId>,
}

impl TryFrom<host::NewTask> for NewTask {
    type Error = Malformed;

    fn try_from(sent: host::NewTask) -> Result<Self, Malformed> {
        let unspecified = |field| Malformed::Unspecified { field };
        let key = sent
            .key
            .as_deref()
            .map(|key| TaskKey::from_field("key", key))
            .transpose()?;
        let kind = TaskKind::from_wire(sent.kind()).ok_or(unspecified("kind"))?;
        let priority = match sent.priority {
            None => Priority::default(),
            Some(_) => Priority::from_wire(sent.priority()).ok_or(unspecified("priority"))?,
        };
        let minimum_risk = sent
            .minimum_risk
            .map(|_| RiskLevel::from_wire(sent.minimum_risk()).ok_or(unspecified("minimum_risk")))
            .transpose()?;
        let project = ProjectName::from_field("project", &sent.project)?;
        let repository = sent
            .repository
            .map(|name| RepositoryName::from_field("repository", &name))
            .transpose()?;
        check_has_repository(kind, repository.is_some())?;
        check_title(&sent.title)?;
        if let Some(text) = &sent.ticket {
            check_ticket(text)?;
        }
        if let Some(text) = &sent.description {
            check_description(text)?;
        }
        check_ticket_and_description(
            sent.ticket.is_some(),
            sent.is_part_of_ticket,
            sent.description.is_some(),
        )?;
        let depends_on: BTreeSet<TaskId> = sent.depends_on.into_iter().map(TaskId).collect();
        let depends_on_keys = sent
            .depends_on_keys
            .iter()
            .map(|key| TaskKey::from_field("depends_on_keys", key))
            .collect::<Result<BTreeSet<_>, _>>()?;
        check_dependency_count(depends_on.len() + depends_on_keys.len())?;
        Ok(Self {
            key,
            project,
            kind,
            repository,
            title: sent.title,
            description: sent.description,
            ticket: sent.ticket,
            is_part_of_ticket: sent.is_part_of_ticket,
            minimum_risk,
            priority,
            depends_on,
            depends_on_keys,
            follow_up: sent.follow_up.map(AttachmentId),
        })
    }
}

pub fn check_title(text: &str) -> Result<(), Malformed> {
    let is_title =
        text.len() <= LONGEST_TITLE && !text.trim().is_empty() && !text.contains(char::is_control);
    is_title.then_some(()).ok_or(Malformed::Title)
}

pub fn check_has_repository(kind: TaskKind, has_repository: bool) -> Result<(), Malformed> {
    if kind == TaskKind::PullRequest && !has_repository {
        Err(Malformed::NoRepository)
    } else {
        Ok(())
    }
}

pub fn check_ticket(text: &str) -> Result<(), Malformed> {
    let parsed = text.parse::<Ticket>();
    parsed.map(drop).map_err(|NotATicket| Malformed::Ticket)
}

pub fn check_description(text: &str) -> Result<(), Malformed> {
    let is_description = text.len() <= LONGEST_DESCRIPTION && !text.trim().is_empty();
    is_description.then_some(()).ok_or(Malformed::Description)
}

pub fn check_ticket_and_description(
    has_ticket: bool,
    is_part_of_ticket: bool,
    has_description: bool,
) -> Result<(), Malformed> {
    if has_ticket {
        Ok(())
    } else if is_part_of_ticket {
        Err(Malformed::PartOfNoTicket)
    } else if has_description {
        Ok(())
    } else {
        Err(Malformed::NothingDescribed)
    }
}

pub fn check_dependency_count(found: usize) -> Result<(), Malformed> {
    check_count("depends_on", 0..=MOST_DEPENDENCIES, found)
}

pub fn check_count(
    field: &'static str,
    allowed: RangeInclusive<usize>,
    found: usize,
) -> Result<(), Malformed> {
    if allowed.contains(&found) {
        return Ok(());
    }
    Err(Malformed::Count {
        field,
        least: *allowed.start(),
        most: *allowed.end(),
        found,
    })
}

/// Which Tasks to list. The default is all of them.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TaskFilter {
    /// Leaves out the Tasks of every other Project.
    pub project: Option<ProjectName>,
    /// Leaves out the Tasks in every other state.
    pub state: Option<TaskState>,
    /// Leaves out the Tasks that ended long enough ago to be folded away.
    pub leaves_out_folded: bool,
}

impl TryFrom<ListTasksRequest> for TaskFilter {
    type Error = Malformed;

    fn try_from(request: ListTasksRequest) -> Result<Self, Malformed> {
        let state = request
            .state
            .map(|_| {
                let field = "state";
                TaskState::from_wire(request.state()).ok_or(Malformed::Unspecified { field })
            })
            .transpose()?;
        let project = request
            .project
            .map(|name| ProjectName::from_field("project", &name))
            .transpose()?;
        Ok(Self {
            project,
            state,
            leaves_out_folded: request.leaves_out_folded,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{DecisionKind, LastVerdict, Move, NotAName, Recommendation};

    fn sent() -> host::NewTask {
        host::NewTask {
            project: "web".into(),
            kind: host::TaskKind::Report.into(),
            title: "Look into caching".into(),
            description: Some("Which cache?".into()),
            ..Default::default()
        }
    }

    fn refusal(change: impl FnOnce(&mut host::NewTask)) -> Option<Malformed> {
        let mut task = sent();
        change(&mut task);
        NewTask::try_from(task).err()
    }

    #[test]
    fn what_is_left_out_is_nothing_and_the_priority_is_normal() {
        assert_eq!(
            NewTask::try_from(sent()).unwrap(),
            NewTask {
                key: None,
                project: "web".parse().unwrap(),
                kind: TaskKind::Report,
                repository: None,
                title: "Look into caching".into(),
                description: Some("Which cache?".into()),
                ticket: None,
                is_part_of_ticket: false,
                minimum_risk: None,
                priority: Priority::Normal,
                depends_on: BTreeSet::new(),
                depends_on_keys: BTreeSet::new(),
                follow_up: None,
            }
        );
    }

    #[test]
    fn everything_that_is_sent_is_kept() {
        let converted = NewTask::try_from(host::NewTask {
            kind: host::TaskKind::PullRequest.into(),
            repository: Some("brig".into()),
            description: None,
            ticket: Some("ENG-123".into()),
            is_part_of_ticket: true,
            minimum_risk: Some(host::RiskLevel::Medium.into()),
            priority: Some(host::Priority::High.into()),
            depends_on: vec![2, 1, 2],
            follow_up: Some(3),
            ..sent()
        })
        .unwrap();
        assert_eq!(converted.kind, TaskKind::PullRequest);
        assert_eq!(converted.repository, Some("brig".parse().unwrap()));
        assert_eq!(converted.description, None);
        assert_eq!(converted.ticket.as_deref(), Some("ENG-123"));
        assert!(converted.is_part_of_ticket);
        assert_eq!(converted.minimum_risk, Some(RiskLevel::Medium));
        assert_eq!(converted.priority, Priority::High);
        assert_eq!(converted.depends_on, [TaskId(1), TaskId(2)].into());
        assert_eq!(converted.follow_up, Some(AttachmentId(3)));
    }

    #[test]
    fn a_title_is_one_line_of_at_most_200_bytes() {
        for title in ["x", &"x".repeat(200), &"é".repeat(100)] {
            assert_eq!(refusal(|task| task.title = title.into()), None);
        }
        for title in [
            "",
            "  ",
            "a\nb",
            "a\n",
            "a\tb",
            "a\u{1b}[2J",
            &"x".repeat(201),
            &format!("x{}", "é".repeat(100)),
        ] {
            let refused = refusal(|task| task.title = title.into());
            assert_eq!(refused, Some(Malformed::Title), "{title:?}");
        }
    }

    #[test]
    fn a_description_is_at_most_64_kib_and_only_a_ticket_replaces_it() {
        for text in ["x", "- a\n\t- b\r\n", &"x".repeat(65_536)] {
            assert_eq!(refusal(|task| task.description = Some(text.into())), None);
        }
        for text in ["", " \n", &"x".repeat(65_537)] {
            for ticket in [None, Some("ENG-1".to_owned())] {
                let refused = refusal(|task| {
                    task.description = Some(text.into());
                    task.ticket = ticket;
                });
                assert_eq!(refused, Some(Malformed::Description));
            }
        }
        let refused = refusal(|task| task.description = None);
        assert_eq!(refused, Some(Malformed::NothingDescribed));
    }

    #[test]
    fn a_ticket_has_one_of_the_two_shapes_and_only_a_task_with_one_is_part_of_it() {
        let refused = refusal(|task| task.ticket = Some("#12".into()));
        assert_eq!(refused, Some(Malformed::Ticket));
        let refused = refusal(|task| task.is_part_of_ticket = true);
        assert_eq!(refused, Some(Malformed::PartOfNoTicket));
    }

    #[test]
    fn a_pull_request_task_names_a_repository() {
        let refused = refusal(|task| task.set_kind(host::TaskKind::PullRequest));
        assert_eq!(refused, Some(Malformed::NoRepository));
    }

    #[test]
    fn a_task_has_at_most_50_dependencies() {
        assert_eq!(refusal(|task| task.depends_on = (1..=50).collect()), None);
        assert_eq!(
            refusal(|task| task.depends_on = (1..=51).collect()),
            Some(Malformed::Count {
                field: "depends_on",
                least: 0,
                most: 50,
                found: 51,
            })
        );
    }

    #[test]
    fn a_field_that_is_missing_or_not_known_is_named() {
        let unspecified = |field| Some(Malformed::Unspecified { field });
        for value in [0, 99] {
            assert_eq!(refusal(|task| task.kind = value), unspecified("kind"));
            let refused = refusal(|task| task.priority = Some(value));
            assert_eq!(refused, unspecified("priority"));
            let refused = refusal(|task| task.minimum_risk = Some(value));
            assert_eq!(refused, unspecified("minimum_risk"));
            let filter = TaskFilter::try_from(ListTasksRequest {
                state: Some(value),
                ..Default::default()
            });
            assert_eq!(filter.err(), unspecified("state"));
        }
        let not_a_name = |field| {
            let reason = NotAName;
            Some(Malformed::Name { field, reason })
        };
        let refused = refusal(|task| task.project = String::new());
        assert_eq!(refused, not_a_name("project"));
        let refused = refusal(|task| task.key = Some("1".into()));
        assert_eq!(refused, not_a_name("key"));
        let refused = refusal(|task| task.depends_on_keys = vec!["1".into()]);
        assert_eq!(refused, not_a_name("depends_on_keys"));
        let refused = refusal(|task| task.repository = Some("a/b".into()));
        assert_eq!(refused, not_a_name("repository"));
    }

    #[test]
    fn a_list_leaves_out_the_folded_tasks_only_when_it_is_asked_to() {
        for leaves_out_folded in [false, true] {
            let filter = TaskFilter::try_from(ListTasksRequest {
                leaves_out_folded,
                ..Default::default()
            });
            let expected = TaskFilter {
                leaves_out_folded,
                ..TaskFilter::default()
            };
            assert_eq!(filter, Ok(expected));
        }
    }

    #[test]
    fn a_task_is_blocked_only_while_a_dependency_is_not_complete() {
        assert_eq!(TaskState::of(None, None, true), TaskState::Blocked);
        assert_eq!(TaskState::of(None, None, false), TaskState::Ready);
        let verdict = |recommendation, answer| {
            Some(LastVerdict {
                recommendation,
                answer,
            })
        };
        let (approved, sent_back) = (Some(DecisionKind::Approve), Some(DecisionKind::SendBack));
        let review_first = Recommendation::ReviewFirst;
        for (verdict, expected) in [
            (None, TaskState::Claimed),
            (verdict(Recommendation::Open, None), TaskState::Claimed),
            (verdict(review_first, None), TaskState::WaitingForReview),
            (verdict(review_first, approved), TaskState::Claimed),
            (verdict(review_first, sent_back), TaskState::Claimed),
        ] {
            let last = Some(Move::Verdict);
            let progress = Progress::of(TaskKind::PullRequest, last, verdict, &[]);
            assert_eq!(TaskState::of(None, progress.as_ref(), false), expected);
        }
        for (end, expected) in [
            (TaskEnd::Complete, TaskState::Complete),
            (TaskEnd::Cancelled, TaskState::Cancelled),
        ] {
            assert_eq!(TaskState::of(Some(end), None, false), expected);
            assert_eq!(TaskState::of(Some(end), None, true), expected);
        }
    }

    #[test]
    fn a_higher_priority_is_the_greater() {
        assert!(Priority::High > Priority::Normal);
        assert!(Priority::Normal > Priority::Low);
    }

    #[test]
    fn every_word_is_read_back_and_no_other() {
        for &word in TaskKind::WORDS {
            assert_eq!(word.parse().map(TaskKind::as_str), Ok(word));
        }
        for &word in Priority::WORDS {
            assert_eq!(word.parse().map(Priority::as_str), Ok(word));
        }
        for &word in RiskLevel::WORDS {
            assert_eq!(word.parse().map(RiskLevel::as_str), Ok(word));
        }
        for &word in TaskState::WORDS {
            assert_eq!(word.parse().map(TaskState::as_str), Ok(word));
        }
        assert!("Ready".parse::<TaskState>().is_err());
    }
}
