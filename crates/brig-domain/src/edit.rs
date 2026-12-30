use std::collections::BTreeSet;

use brig_proto::host::EditTaskRequest;
use brig_proto::host::edit_task_request::{
    NewDescription, NewMinimumRisk, NewRepository, NewTicket,
};

use crate::task::{
    check_dependency_count, check_description, check_has_repository, check_ticket,
    check_ticket_and_description, check_title,
};
use crate::{Malformed, Priority, RepositoryName, RiskLevel, TaskId, TaskKind};

/// Everything about a Task that an edit can change.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaskFields {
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
    /// The Tasks it depends on.
    pub depends_on: BTreeSet<TaskId>,
}

/// What becomes of a field that may be empty.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum NewValue<T> {
    /// What it was.
    #[default]
    Unchanged,
    /// This.
    Something(T),
    /// It is empty.
    Nothing,
}

impl<T: Clone> NewValue<T> {
    /// What the field is after an edit.
    #[must_use]
    pub fn after(&self, before: Option<T>) -> Option<T> {
        match self {
            Self::Unchanged => before,
            Self::Something(value) => Some(value.clone()),
            Self::Nothing => None,
        }
    }
}

/// An edit of a Task. Only the checked conversion makes one.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct TaskEdit {
    /// The Task.
    pub task: TaskId,
    /// What becomes of the Repository it must be worked in.
    pub repository: NewValue<RepositoryName>,
    /// The title, when it changes.
    pub title: Option<String>,
    /// What becomes of the description.
    pub description: NewValue<String>,
    /// What becomes of the Ticket's identifier.
    pub ticket: NewValue<String>,
    /// Whether the Task is only part of its Ticket, when that changes.
    pub is_part_of_ticket: Option<bool>,
    /// What becomes of the least Risk Level.
    pub minimum_risk: NewValue<RiskLevel>,
    /// The priority, when it changes.
    pub priority: Option<Priority>,
    /// The Tasks it depends on from now on, beside the ones it depends on already.
    pub depends_on: BTreeSet<TaskId>,
    /// The Tasks it no longer depends on.
    pub no_longer_depends_on: BTreeSet<TaskId>,
}

impl TaskEdit {
    /// What the fields of a Task of this kind become, when they may be so together.
    pub fn after(&self, kind: TaskKind, before: &TaskFields) -> Result<TaskFields, Malformed> {
        let depends_on = &before.depends_on | &self.depends_on;
        let after = TaskFields {
            repository: self.repository.after(before.repository.clone()),
            title: self.title.as_ref().unwrap_or(&before.title).clone(),
            description: self.description.after(before.description.clone()),
            ticket: self.ticket.after(before.ticket.clone()),
            is_part_of_ticket: self.is_part_of_ticket.unwrap_or(before.is_part_of_ticket),
            minimum_risk: self.minimum_risk.after(before.minimum_risk),
            priority: self.priority.unwrap_or(before.priority),
            depends_on: &depends_on - &self.no_longer_depends_on,
        };
        check_has_repository(kind, after.repository.is_some())?;
        check_ticket_and_description(
            after.ticket.is_some(),
            after.is_part_of_ticket,
            after.description.is_some(),
        )?;
        check_dependency_count(after.depends_on.len())?;
        Ok(after)
    }
}

impl TryFrom<EditTaskRequest> for TaskEdit {
    type Error = Malformed;

    fn try_from(request: EditTaskRequest) -> Result<Self, Malformed> {
        let unspecified = |field| Malformed::Unspecified { field };
        let priority = request
            .priority
            .map(|_| Priority::from_wire(request.priority()).ok_or(unspecified("priority")))
            .transpose()?;
        let minimum_risk = match request.new_minimum_risk {
            None => NewValue::Unchanged,
            Some(NewMinimumRisk::NoMinimumRisk(_)) => NewValue::Nothing,
            Some(NewMinimumRisk::MinimumRisk(level)) => NewValue::Something(
                level
                    .try_into()
                    .ok()
                    .and_then(RiskLevel::from_wire)
                    .ok_or(unspecified("minimum_risk"))?,
            ),
        };
        if let Some(text) = &request.title {
            check_title(text)?;
        }
        let ticket = match request.new_ticket {
            None => NewValue::Unchanged,
            Some(NewTicket::NoTicket(_)) => NewValue::Nothing,
            Some(NewTicket::Ticket(text)) => {
                check_ticket(&text)?;
                NewValue::Something(text)
            }
        };
        let description = match request.new_description {
            None => NewValue::Unchanged,
            Some(NewDescription::NoDescription(_)) => NewValue::Nothing,
            Some(NewDescription::Description(text)) => {
                check_description(&text)?;
                NewValue::Something(text)
            }
        };
        let repository = match request.new_repository {
            None => NewValue::Unchanged,
            Some(NewRepository::NoRepository(_)) => NewValue::Nothing,
            Some(NewRepository::Repository(name)) => {
                NewValue::Something(RepositoryName::from_field("repository", &name)?)
            }
        };
        let depends_on: BTreeSet<_> = request.depends_on.into_iter().map(TaskId).collect();
        let no_longer_depends_on: BTreeSet<_> = request
            .no_longer_depends_on
            .into_iter()
            .map(TaskId)
            .collect();
        if let Some(&both) = depends_on.intersection(&no_longer_depends_on).next() {
            return Err(Malformed::DependencyAddedAndRemoved(both));
        }
        Ok(Self {
            task: TaskId(request.id),
            repository,
            title: request.title,
            description,
            ticket,
            is_part_of_ticket: request.is_part_of_ticket,
            minimum_risk,
            priority,
            depends_on,
            no_longer_depends_on,
        })
    }
}

#[cfg(test)]
mod tests {
    use brig_proto::host::{self, Nothing};

    use super::*;

    fn before() -> TaskFields {
        TaskFields {
            repository: Some("brig".parse().unwrap()),
            title: "Look into caching".into(),
            description: Some("Which cache?".into()),
            ticket: Some("ENG-1".into()),
            is_part_of_ticket: true,
            minimum_risk: Some(RiskLevel::Low),
            priority: Priority::Normal,
            depends_on: [TaskId(1), TaskId(2)].into(),
        }
    }

    fn after(request: EditTaskRequest) -> Result<TaskFields, Malformed> {
        TaskEdit::try_from(request)?.after(TaskKind::Report, &before())
    }

    #[test]
    fn only_the_fields_that_are_given_change() {
        assert_eq!(after(EditTaskRequest::default()), Ok(before()));
        assert_eq!(
            after(EditTaskRequest {
                title: Some("Look again".into()),
                ..Default::default()
            }),
            Ok(TaskFields {
                title: "Look again".into(),
                ..before()
            })
        );
        assert_eq!(
            after(EditTaskRequest {
                id: 7,
                title: Some("Look again".into()),
                new_description: Some(NewDescription::Description("Why?".into())),
                new_ticket: Some(NewTicket::Ticket("owner/repo#12".into())),
                is_part_of_ticket: Some(false),
                new_minimum_risk: Some(NewMinimumRisk::MinimumRisk(host::RiskLevel::High.into())),
                priority: Some(host::Priority::High.into()),
                depends_on: vec![3, 2, 3],
                no_longer_depends_on: vec![1],
                new_repository: Some(NewRepository::Repository("site".into())),
            }),
            Ok(TaskFields {
                repository: Some("site".parse().unwrap()),
                title: "Look again".into(),
                description: Some("Why?".into()),
                ticket: Some("owner/repo#12".into()),
                is_part_of_ticket: false,
                minimum_risk: Some(RiskLevel::High),
                priority: Priority::High,
                depends_on: [TaskId(2), TaskId(3)].into(),
            })
        );
    }

    #[test]
    fn an_optional_field_can_be_cleared_while_the_rest_still_holds() {
        let no_description = Some(NewDescription::NoDescription(Nothing {}));
        let no_ticket = Some(NewTicket::NoTicket(Nothing {}));
        let cleared = after(EditTaskRequest {
            new_description: no_description.clone(),
            new_minimum_risk: Some(NewMinimumRisk::NoMinimumRisk(Nothing {})),
            ..Default::default()
        });
        let cleared = cleared.unwrap();
        assert_eq!((cleared.description, cleared.minimum_risk), (None, None));
        let cleared = after(EditTaskRequest {
            new_ticket: no_ticket.clone(),
            is_part_of_ticket: Some(false),
            ..Default::default()
        });
        assert_eq!(cleared.unwrap().ticket, None);

        let refused = after(EditTaskRequest {
            new_ticket: no_ticket.clone(),
            ..Default::default()
        });
        assert_eq!(refused, Err(Malformed::PartOfNoTicket));
        let refused = after(EditTaskRequest {
            new_description: no_description,
            new_ticket: no_ticket,
            is_part_of_ticket: Some(false),
            ..Default::default()
        });
        assert_eq!(refused, Err(Malformed::NothingDescribed));
    }

    #[test]
    fn only_a_report_task_can_be_left_without_a_repository() {
        let request = EditTaskRequest {
            new_repository: Some(NewRepository::NoRepository(Nothing {})),
            ..Default::default()
        };
        let edit = TaskEdit::try_from(request).unwrap();
        let report = edit.after(TaskKind::Report, &before()).unwrap();
        assert_eq!(report.repository, None);
        let pull_request = edit.after(TaskKind::PullRequest, &before());
        assert_eq!(pull_request, Err(Malformed::NoRepository));
    }

    #[test]
    fn what_is_given_keeps_the_rules_of_a_new_task() {
        let unspecified = |field| Malformed::Unspecified { field };
        for (request, expected) in [
            (
                EditTaskRequest {
                    title: Some("a\nb".into()),
                    ..Default::default()
                },
                Malformed::Title,
            ),
            (
                EditTaskRequest {
                    new_description: Some(NewDescription::Description("x".repeat(65_537))),
                    ..Default::default()
                },
                Malformed::Description,
            ),
            (
                EditTaskRequest {
                    new_description: Some(NewDescription::Description(String::new())),
                    ..Default::default()
                },
                Malformed::Description,
            ),
            (
                EditTaskRequest {
                    new_ticket: Some(NewTicket::Ticket("#12".into())),
                    ..Default::default()
                },
                Malformed::Ticket,
            ),
            (
                EditTaskRequest {
                    new_minimum_risk: Some(NewMinimumRisk::MinimumRisk(0)),
                    ..Default::default()
                },
                unspecified("minimum_risk"),
            ),
            (
                EditTaskRequest {
                    new_minimum_risk: Some(NewMinimumRisk::MinimumRisk(99)),
                    ..Default::default()
                },
                unspecified("minimum_risk"),
            ),
            (
                EditTaskRequest {
                    priority: Some(0),
                    ..Default::default()
                },
                unspecified("priority"),
            ),
            (
                EditTaskRequest {
                    depends_on: vec![3, 4],
                    no_longer_depends_on: vec![1, 4],
                    ..Default::default()
                },
                Malformed::DependencyAddedAndRemoved(TaskId(4)),
            ),
        ] {
            assert_eq!(after(request), Err(expected));
        }
    }

    #[test]
    fn a_task_still_has_at_most_50_dependencies() {
        let with = |last, no_longer: &[i64]| {
            let edited = after(EditTaskRequest {
                depends_on: (3..=last).collect(),
                no_longer_depends_on: no_longer.into(),
                ..Default::default()
            });
            edited.map(|fields| fields.depends_on.len())
        };
        assert_eq!(with(50, &[]), Ok(50));
        assert_eq!(with(51, &[1]), Ok(50));
        let refused = Err(Malformed::Count {
            field: "depends_on",
            least: 0,
            most: 50,
            found: 51,
        });
        assert_eq!(with(51, &[]), refused);
    }
}
