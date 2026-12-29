use crate::Move;
use crate::words::words;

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

    /// The Moves the Coordinator accepts from here.
    #[must_use]
    pub const fn accepted_next(self) -> &'static [Move] {
        match self {
            Self::Plan => &[Move::Plan],
            Self::Investigate => &[Move::Report],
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
            let [next] = stage.accepted_next() else {
                panic!("{stage:?} accepts more than one Move");
            };
            last = Some(*next);
        }
        assert_eq!(stages, [Stage::Plan, Stage::Investigate]);
        assert_eq!(last, Some(Move::Report));
    }
}
