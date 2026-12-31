use brig_proto::worker::{self, ImplementRequest, PlanRequest, ReportRequest};

use crate::change::planned_changes;
use crate::words::words;
use crate::{
    AttachmentId, AttachmentLabel, ChangeKey, CommitId, Malformed, PlannedChange, TaskId, TaskKind,
};

/// A Worker's statement that a Stage has ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Move {
    /// The plan is written.
    Plan,
    /// The report is handed in, which completes the Task.
    Report,
    /// A Change is built.
    Implement,
}

words!(only Move {
    Plan = "plan",
    Report = "report",
    Implement = "implement",
});

impl Move {
    /// The label of the Attachment the Move rests on.
    #[must_use]
    pub const fn rests_on(self) -> AttachmentLabel {
        match self {
            Self::Plan => AttachmentLabel::Plan,
            Self::Report => AttachmentLabel::Report,
            Self::Implement => AttachmentLabel::Evidence,
        }
    }
}

impl From<Move> for worker::Move {
    fn from(value: Move) -> Self {
        match value {
            Move::Plan => Self::Plan,
            Move::Report => Self::Report,
            Move::Implement => Self::Implement,
        }
    }
}

/// The values a Move carries beside its Attachment.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MoveValues {
    /// Those of a plan: its Changes in order, the lowest first. A report Task has none.
    Plan(Vec<PlannedChange>),
    /// Those of a report, which are none.
    Report,
    /// Those of an implement Move.
    Implement(BuiltChange),
}

/// What a Worker says of a Change it built.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BuiltChange {
    /// The key of the Change.
    pub change: ChangeKey,
    /// The commit its own diff starts from. None stands for the recorded head of the Change below.
    pub base: Option<CommitId>,
    /// The commit it ends at.
    pub head: CommitId,
}

/// A Move as a Worker makes it. Two that are equal are the same Move made twice.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewMove {
    /// The Task whose Stage has ended.
    pub task: TaskId,
    /// Which Move it is, with its values.
    pub values: MoveValues,
    /// The Attachment it rests on.
    pub attachment: AttachmentId,
}

impl NewMove {
    /// Which Move it is.
    #[must_use]
    pub const fn kind(&self) -> Move {
        match self.values {
            MoveValues::Plan(_) => Move::Plan,
            MoveValues::Report => Move::Report,
            MoveValues::Implement(_) => Move::Implement,
        }
    }

    /// The Changes of a plan. Empty for every other Move.
    #[must_use]
    pub fn changes(&self) -> &[PlannedChange] {
        match &self.values {
            MoveValues::Plan(changes) => changes,
            MoveValues::Report | MoveValues::Implement(_) => &[],
        }
    }

    /// The kind of Task the Move is for.
    #[must_use]
    pub fn task_kind(&self) -> TaskKind {
        match &self.values {
            MoveValues::Plan(changes) if changes.is_empty() => TaskKind::Report,
            MoveValues::Report => TaskKind::Report,
            MoveValues::Plan(_) | MoveValues::Implement(_) => TaskKind::PullRequest,
        }
    }

    /// Whether this is an accepted Move made again. One that names no base is, whatever base the
    /// accepted one was given.
    #[must_use]
    pub fn repeats(&self, accepted: &Self) -> bool {
        match (&self.values, &accepted.values) {
            (MoveValues::Implement(made), MoveValues::Implement(before)) if made.base.is_none() => {
                let is_same_change = made.change == before.change && made.head == before.head;
                is_same_change
                    && self.task == accepted.task
                    && self.attachment == accepted.attachment
            }
            _ => self == accepted,
        }
    }
}

impl TryFrom<PlanRequest> for NewMove {
    type Error = Malformed;

    fn try_from(request: PlanRequest) -> Result<Self, Malformed> {
        Ok(Self {
            task: TaskId(request.task_id),
            values: MoveValues::Plan(planned_changes(request.changes)?),
            attachment: AttachmentId(request.plan_attachment_id),
        })
    }
}

impl TryFrom<ImplementRequest> for NewMove {
    type Error = Malformed;

    fn try_from(request: ImplementRequest) -> Result<Self, Malformed> {
        let base = request.base.as_deref();
        Ok(Self {
            task: TaskId(request.task_id),
            values: MoveValues::Implement(BuiltChange {
                change: ChangeKey::from_field("change", request.change)?,
                base: base
                    .map(|base| CommitId::from_field("base", base))
                    .transpose()?,
                head: CommitId::from_field("head", &request.head)?,
            }),
            attachment: AttachmentId(request.evidence_attachment_id),
        })
    }
}

impl TryFrom<ReportRequest> for NewMove {
    type Error = Malformed;

    fn try_from(request: ReportRequest) -> Result<Self, Malformed> {
        if request.commit.is_some() {
            return Err(Malformed::CommitNotTaken);
        }
        Ok(Self {
            task: TaskId(request.task_id),
            values: MoveValues::Report,
            attachment: AttachmentId(request.report_attachment_id),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_report_with_a_commit_is_refused_and_not_accepted_without_it() {
        let mut request = ReportRequest {
            task_id: 1,
            report_attachment_id: 2,
            commit: None,
        };
        let expected = NewMove {
            task: TaskId(1),
            values: MoveValues::Report,
            attachment: AttachmentId(2),
        };
        assert_eq!(NewMove::try_from(request.clone()), Ok(expected));
        for commit in [String::new(), "a".repeat(40)] {
            request.commit = Some(commit);
            let refused = NewMove::try_from(request.clone());
            assert_eq!(refused, Err(Malformed::CommitNotTaken));
        }
    }

    fn implement(base: Option<&str>, head: &str) -> ImplementRequest {
        ImplementRequest {
            task_id: 1,
            change: "api".into(),
            base: base.map(Into::into),
            head: head.into(),
            evidence_attachment_id: 2,
        }
    }

    #[test]
    fn an_implement_move_names_its_commits_in_full() {
        let (base, head) = ("a".repeat(40), "b".repeat(40));
        for (base, head, field) in [
            (Some("main"), &*head, "base"),
            (Some(""), &head, "base"),
            (Some(&*base), "HEAD", "head"),
            (None, "", "head"),
        ] {
            let refused = NewMove::try_from(implement(base, head));
            assert_eq!(refused, Err(Malformed::CommitId { field }));
        }
        let made = NewMove::try_from(implement(Some(&base), &head)).unwrap();
        assert_eq!(made.kind(), Move::Implement);
        assert_eq!(made.task_kind(), TaskKind::PullRequest);
    }

    #[test]
    fn an_implement_move_with_no_base_repeats_one_that_was_given_its_base() {
        let (base, head) = ("a".repeat(40), "b".repeat(40));
        let made = |base, head: &str| NewMove::try_from(implement(base, head)).unwrap();
        let accepted = made(Some(&*base), &head);
        assert!(accepted.repeats(&accepted));
        assert!(made(None, &head).repeats(&accepted));
        assert!(!made(Some(&*head), &head).repeats(&accepted));
        assert!(!made(None, &base).repeats(&accepted));
        let other = NewMove {
            attachment: AttachmentId(3),
            ..made(None, &head)
        };
        assert!(!other.repeats(&accepted));
    }

    #[test]
    fn every_word_is_read_back() {
        for &word in Move::WORDS {
            assert_eq!(word.parse().map(Move::as_str), Ok(word));
        }
    }
}
