use crate::words::words;
use crate::{Move, TaskKind};

/// A step in a Worker's progress through a claimed Task.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stage {
    /// Working out what to do. Every Claim starts here.
    Plan,
    /// Finding out what the report will say.
    Investigate,
    /// Building a Change.
    Implement,
    /// Running the repository's checks on a Change.
    Checks,
}

words!(Stage {
    Plan = "plan",
    Investigate = "investigate",
    Implement = "implement",
    Checks = "checks",
});

impl Stage {
    /// The Stage a Task of this kind is in after the last Move accepted under its Claim. None when that Move
    /// completed the Task.
    #[must_use]
    pub const fn after(kind: TaskKind, last: Option<Move>) -> Option<Self> {
        match (kind, last) {
            (_, None) => Some(Self::Plan),
            (TaskKind::PullRequest, Some(Move::Plan)) => Some(Self::Implement),
            (TaskKind::Report, Some(Move::Plan)) => Some(Self::Investigate),
            (_, Some(Move::Implement)) => Some(Self::Checks),
            (_, Some(Move::Report)) => None,
        }
    }

    /// The Moves the Coordinator accepts from here on a Task of this kind.
    #[must_use]
    pub const fn accepted_next(self, kind: TaskKind) -> &'static [Move] {
        match (kind, self) {
            (_, Self::Plan) => &[Move::Plan],
            (TaskKind::Report, Self::Investigate) => &[Move::Report],
            (TaskKind::PullRequest, Self::Implement | Self::Checks) => &[Move::Implement],
            (TaskKind::PullRequest, Self::Investigate)
            | (TaskKind::Report, Self::Implement | Self::Checks) => &[],
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_report_task_goes_from_plan_to_investigate_to_complete() {
        let mut last = None;
        let mut stages = Vec::new();
        while let Some(stage) = Stage::after(TaskKind::Report, last) {
            stages.push(stage);
            let [next] = stage.accepted_next(TaskKind::Report) else {
                panic!("{stage:?} accepts more than one Move");
            };
            last = Some(*next);
        }
        assert_eq!(stages, [Stage::Plan, Stage::Investigate]);
        assert_eq!(last, Some(Move::Report));
    }

    #[test]
    fn a_pull_request_task_goes_from_plan_to_implement_to_checks_and_no_further_yet() {
        let kind = TaskKind::PullRequest;
        let stage = Stage::after(kind, None).unwrap();
        assert_eq!(stage, Stage::Plan);
        assert_eq!(stage.accepted_next(kind), [Move::Plan]);
        let stage = Stage::after(kind, Some(Move::Plan)).unwrap();
        assert_eq!(stage, Stage::Implement);
        assert_eq!(stage.accepted_next(kind), [Move::Implement]);
        let stage = Stage::after(kind, Some(Move::Implement)).unwrap();
        assert_eq!(stage, Stage::Checks);
        assert_eq!(stage.accepted_next(kind), [Move::Implement]);
    }
}
