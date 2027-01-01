use std::fmt;

use brig_proto::host::{RejectRequest, SendBackRequest};
use sha2::{Digest, Sha256};

use crate::reason::reason_given;
use crate::text::plain_text;
use crate::words::words;
use crate::{Malformed, TaskId};

/// The number of an accepted Verdict, which no other Verdict has on any Task.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct VerdictId(pub i64);

impl fmt::Display for VerdictId {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(formatter)
    }
}

/// What the Operator answered to a Verdict that asked for a review.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DecisionKind {
    /// Open the pull requests of the Changes as they are.
    Approve,
    /// Revise the Changes and give another Verdict.
    SendBack,
    /// Stop, which cancels the Task.
    Reject,
}

words!(only DecisionKind {
    Approve = "approve",
    SendBack = "send-back",
    Reject = "reject",
});

/// A Task to approve.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NewApproval {
    /// The Task.
    pub task: TaskId,
    /// The Verdict it answers.
    pub verdict: VerdictId,
}

/// A Task to send back. Only the checked conversion makes one.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct NewSendBack {
    /// The Task.
    pub task: TaskId,
    /// The Verdict it answers.
    pub verdict: VerdictId,
    /// The feedback, exactly as it was sent.
    pub feedback: String,
}

impl NewSendBack {
    /// Checks a request against the most bytes a text may hold. Nothing is cut or changed.
    pub fn checked(request: SendBackRequest, most_bytes: u32) -> Result<Self, Malformed> {
        Ok(Self {
            task: TaskId(request.id),
            verdict: VerdictId(request.verdict_id),
            feedback: plain_text("text", request.text, most_bytes)?,
        })
    }

    /// The SHA-256 hash of the feedback.
    #[must_use]
    pub fn feedback_hash(&self) -> [u8; 32] {
        Sha256::digest(&self.feedback).into()
    }
}

/// A Task to reject. Only the checked conversion makes one.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct NewRejection {
    /// The Task.
    pub task: TaskId,
    /// The Verdict it answers.
    pub verdict: VerdictId,
    /// Why, when a reason was given.
    pub reason: Option<String>,
}

impl TryFrom<RejectRequest> for NewRejection {
    type Error = Malformed;

    fn try_from(request: RejectRequest) -> Result<Self, Malformed> {
        Ok(Self {
            task: TaskId(request.id),
            verdict: VerdictId(request.verdict_id),
            reason: reason_given(request.reason)?,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn feedback_is_held_to_the_rules_of_any_attachment() {
        let checked = |text: &str| {
            let request = SendBackRequest {
                id: 7,
                verdict_id: 3,
                text: text.into(),
            };
            NewSendBack::checked(request, 64)
        };
        let expected = NewSendBack {
            task: TaskId(7),
            verdict: VerdictId(3),
            feedback: "- Use the\n\tsecond one\n".into(),
        };
        assert_eq!(checked("- Use the\n\tsecond one\n"), Ok(expected));
        let field = "text";
        let too_long = Malformed::TextTooLong {
            field,
            most: 64,
            found: 65,
        };
        for (text, refused) in [
            (&*"x".repeat(65), too_long),
            ("", Malformed::BlankText { field }),
            (" \n", Malformed::BlankText { field }),
            ("\u{1b}[2J", Malformed::ControlCharacter { field }),
        ] {
            assert_eq!(checked(text), Err(refused));
        }
    }

    #[test]
    fn a_rejection_is_held_to_the_rules_of_any_reason() {
        let checked = |reason: Option<&str>| {
            let request = RejectRequest {
                id: 7,
                verdict_id: 3,
                reason: reason.map(Into::into),
            };
            NewRejection::try_from(request).map(|rejection| rejection.reason)
        };
        for reason in [None, Some("- Not needed\n- Too late")] {
            assert_eq!(checked(reason), Ok(reason.map(Into::into)));
        }
        for reason in ["", " \n", &"x".repeat(2_001)] {
            assert_eq!(checked(Some(reason)), Err(Malformed::Reason));
        }
    }
}
