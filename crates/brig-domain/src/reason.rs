use brig_proto::host::{CancelTaskRequest, ReleaseTaskRequest};

use crate::{Malformed, TaskId};

pub const LONGEST_REASON: usize = 2_000;

/// A Task the host side cancels or releases, and why. Only the checked conversions make one.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct TaskAndReason {
    /// The Task.
    pub task: TaskId,
    /// Why, when a reason was given.
    pub reason: Option<String>,
}

impl TaskAndReason {
    fn checked(task: i64, reason: Option<String>) -> Result<Self, Malformed> {
        Ok(Self {
            task: TaskId(task),
            reason: reason_given(reason)?,
        })
    }
}

pub fn reason_given(reason: Option<String>) -> Result<Option<String>, Malformed> {
    let is_reason = |text: &str| text.len() <= LONGEST_REASON && !text.trim().is_empty();
    if reason.as_deref().is_some_and(|text| !is_reason(text)) {
        return Err(Malformed::Reason);
    }
    Ok(reason)
}

impl TryFrom<CancelTaskRequest> for TaskAndReason {
    type Error = Malformed;

    fn try_from(request: CancelTaskRequest) -> Result<Self, Malformed> {
        Self::checked(request.id, request.reason)
    }
}

impl TryFrom<ReleaseTaskRequest> for TaskAndReason {
    type Error = Malformed;

    fn try_from(request: ReleaseTaskRequest) -> Result<Self, Malformed> {
        Self::checked(request.id, request.reason)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn both(reason: Option<&str>) -> [Result<TaskAndReason, Malformed>; 2] {
        let reason = reason.map(str::to_owned);
        let cancel = CancelTaskRequest {
            id: 7,
            reason: reason.clone(),
        };
        let release = ReleaseTaskRequest { id: 7, reason };
        [cancel.try_into(), release.try_into()]
    }

    #[test]
    fn a_reason_is_optional_and_at_most_2_000_bytes() {
        for text in [None, Some("x"), Some("- a\n- b"), Some(&*"é".repeat(1_000))] {
            let expected = TaskAndReason {
                task: TaskId(7),
                reason: text.map(Into::into),
            };
            assert_eq!(both(text), [Ok(expected.clone()), Ok(expected)]);
        }
        for text in ["", " \n", &"x".repeat(2_001), &"é".repeat(1_001)] {
            let refused = Err(Malformed::Reason);
            assert_eq!(both(Some(text)), [refused.clone(), refused]);
        }
    }
}
