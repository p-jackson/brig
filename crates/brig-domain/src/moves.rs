use brig_proto::worker::{self, PlanRequest, ReportRequest};

use crate::change::planned_changes;
use crate::words::words;
use crate::{AttachmentId, AttachmentLabel, Malformed, PlannedChange, TaskId, TaskKind};

/// A Worker's statement that a Stage has ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Move {
    /// The plan is written.
    Plan,
    /// The report is handed in, which completes the Task.
    Report,
}

words!(only Move {
    Plan = "plan",
    Report = "report",
});

impl Move {
    /// The label of the Attachment the Move rests on.
    #[must_use]
    pub const fn rests_on(self) -> AttachmentLabel {
        match self {
            Self::Plan => AttachmentLabel::Plan,
            Self::Report => AttachmentLabel::Report,
        }
    }
}

impl From<Move> for worker::Move {
    fn from(value: Move) -> Self {
        match value {
            Move::Plan => Self::Plan,
            Move::Report => Self::Report,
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
        }
    }

    /// The Changes of a plan. Empty for every other Move.
    #[must_use]
    pub fn changes(&self) -> &[PlannedChange] {
        match &self.values {
            MoveValues::Plan(changes) => changes,
            MoveValues::Report => &[],
        }
    }

    /// The kind of Task the Move is for.
    #[must_use]
    pub fn task_kind(&self) -> TaskKind {
        if self.changes().is_empty() {
            TaskKind::Report
        } else {
            TaskKind::PullRequest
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

    #[test]
    fn every_word_is_read_back() {
        for &word in Move::WORDS {
            assert_eq!(word.parse().map(Move::as_str), Ok(word));
        }
    }
}
