use crate::words::words;
use crate::{Move, TaskKind};

/// A step in a Worker's progress through a claimed Task.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stage {
    /// Working out what to do. Every Claim starts here.
    Plan,
    /// Finding out what the report will say.
    Investigate,
}

words!(Stage {
    Plan = "plan",
    Investigate = "investigate",
});

impl Stage {
    /// The Stage a Task is in after the last Move accepted under its Claim. None when that Move
    /// completed the Task.
    #[must_use]
    pub const fn after(last: Option<Move>) -> Option<Self> {
        match last {
            None => Some(Self::Plan),
            Some(Move::Plan) => Some(Self::Investigate),
            Some(Move::Report) => None,
        }
    }

    /// The Moves the Coordinator accepts from here on a Task of this kind. A pull-request Task has
    /// none yet.
    #[must_use]
    pub const fn accepted_next(self, kind: TaskKind) -> &'static [Move] {
        match (kind, self) {
            (TaskKind::PullRequest, _) => &[],
            (TaskKind::Report, Self::Plan) => &[Move::Plan],
            (TaskKind::Report, Self::Investigate) => &[Move::Report],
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
        while let Some(stage) = Stage::after(last) {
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
    fn a_pull_request_task_starts_at_plan_and_goes_no_further_yet() {
        let stage = Stage::after(None).unwrap();
        assert_eq!(stage, Stage::Plan);
        assert_eq!(stage.accepted_next(TaskKind::PullRequest), []);
    }
}
