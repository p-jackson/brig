use std::time::Duration;

use brig_proto::LONGEST_HOLD;
use brig_proto::worker::{StuckRequest, WaitRequest};

use crate::text::plain_text;
use crate::{Malformed, TaskId};

const LONGEST_STUCK_REASON: u32 = 2_000;

/// A Worker's word that it cannot carry on with its Task. Only the checked conversion makes one.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct NewStuckReason {
    /// The Task.
    pub task: TaskId,
    /// Why, exactly as it was sent.
    pub text: String,
}

impl TryFrom<StuckRequest> for NewStuckReason {
    type Error = Malformed;

    fn try_from(request: StuckRequest) -> Result<Self, Malformed> {
        Ok(Self {
            task: TaskId(request.task_id),
            text: plain_text("reason", request.reason, LONGEST_STUCK_REASON)?,
        })
    }
}

/// A call that a Worker wants held until something changes for its Task. Only the checked
/// conversion makes one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct NewWait {
    /// The Task.
    pub task: TaskId,
    /// How long to hold the call while nothing changes.
    pub hold: Duration,
}

impl TryFrom<WaitRequest> for NewWait {
    type Error = Malformed;

    fn try_from(request: WaitRequest) -> Result<Self, Malformed> {
        let hold = Duration::from_millis(request.hold_ms.into());
        if hold.is_zero() || hold > LONGEST_HOLD {
            return Err(Malformed::Hold);
        }
        Ok(Self {
            task: TaskId(request.task_id),
            hold,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stuck(reason: &str) -> Result<NewStuckReason, Malformed> {
        let reason = reason.into();
        StuckRequest { task_id: 7, reason }.try_into()
    }

    #[test]
    fn a_stuck_reason_is_plain_text_of_at_most_2_000_bytes() {
        let field = "reason";
        for text in ["x", "- a\n\t- b\n", &"é".repeat(1_000)] {
            let expected = NewStuckReason {
                task: TaskId(7),
                text: text.into(),
            };
            assert_eq!(stuck(text), Ok(expected));
        }
        for text in ["x".repeat(2_001), "é".repeat(1_001)] {
            let expected = Malformed::TextTooLong {
                field,
                most: 2_000,
                found: text.len(),
            };
            assert_eq!(stuck(&text), Err(expected));
        }
        for text in ["", " \n"] {
            assert_eq!(stuck(text), Err(Malformed::BlankText { field }));
        }
        let refused = Err(Malformed::ControlCharacter { field });
        assert_eq!(stuck("\u{1b}[2J"), refused);
    }

    #[test]
    fn a_wait_is_held_for_a_millisecond_to_nine_minutes() {
        for (hold_ms, is_held) in [
            (0, false),
            (1, true),
            (540_000, true),
            (540_001, false),
            (u32::MAX, false),
        ] {
            let wait = NewWait::try_from(WaitRequest {
                task_id: 7,
                hold_ms,
            });
            let expected = NewWait {
                task: TaskId(7),
                hold: Duration::from_millis(hold_ms.into()),
            };
            let expected = is_held.then_some(expected).ok_or(Malformed::Hold);
            assert_eq!(wait, expected, "{hold_ms}");
        }
    }
}
