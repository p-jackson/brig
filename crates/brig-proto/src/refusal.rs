use std::fmt;
use std::time::Duration;

use prost::Message;
use tonic::{Code, Status};

use crate::worker::{Move, Refusal, RefusalReason};

const NANOSECONDS_IN_A_MILLISECOND: u128 = 1_000_000;

/// The kind of a Refusal, which decides its gRPC status.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RefusalKind {
    /// No token, a wrong token or another port's token.
    Identity,
    /// A call the port does not serve, or a compressed request.
    UnknownCall,
    /// Calls made faster than they may be.
    Rate,
    /// The protocol version is missing or not supported.
    Version,
    /// A message over its service's cap.
    Size,
    /// A request that is not what it should be.
    Malformed,
    /// A Task or an Attachment the caller may not name.
    NotAllowed,
    /// One more of something the caller has as many of as it may.
    Count,
    /// A call that cannot be accepted where the caller stands now.
    OutOfOrder,
    /// The same call may succeed when it is made again.
    TryAgain,
    /// A bug or a database error.
    CoordinatorsFault,
}

impl RefusalKind {
    /// The kind of an answer that carries no detail. Only identity, size and an unknown call are
    /// meant to be told by the status alone.
    #[must_use]
    pub fn without_detail(code: Code) -> Self {
        match code {
            Code::Unauthenticated => Self::Identity,
            Code::Unimplemented => Self::UnknownCall,
            Code::FailedPrecondition => Self::Version,
            Code::OutOfRange => Self::Size,
            Code::InvalidArgument => Self::Malformed,
            Code::PermissionDenied => Self::NotAllowed,
            Code::ResourceExhausted => Self::Rate,
            Code::Unavailable => Self::TryAgain,
            _ => Self::CoordinatorsFault,
        }
    }

    fn code(self) -> Code {
        match self {
            Self::Identity => Code::Unauthenticated,
            Self::UnknownCall => Code::Unimplemented,
            Self::Version | Self::OutOfOrder => Code::FailedPrecondition,
            Self::Size => Code::OutOfRange,
            Self::Malformed => Code::InvalidArgument,
            Self::NotAllowed => Code::PermissionDenied,
            Self::Rate | Self::Count => Code::ResourceExhausted,
            Self::TryAgain => Code::Unavailable,
            Self::CoordinatorsFault => Code::Internal,
        }
    }
}

impl fmt::Display for RefusalKind {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::Identity => "identity",
            Self::UnknownCall => "unknown call",
            Self::Rate => "rate",
            Self::Version => "version",
            Self::Size => "size",
            Self::Malformed => "malformed",
            Self::NotAllowed => "not allowed",
            Self::Count => "count",
            Self::OutOfOrder => "out of order",
            Self::TryAgain => "try again",
            Self::CoordinatorsFault => "Coordinator's fault",
        })
    }
}

impl RefusalReason {
    /// The kind the reason belongs to.
    #[must_use]
    pub fn kind(self) -> RefusalKind {
        match self {
            Self::TooManyCalls => RefusalKind::Rate,
            Self::Version => RefusalKind::Version,
            Self::NotGrpc
            | Self::NotOneMessage
            | Self::NotProtobuf
            | Self::NotCanonical
            | Self::Field
            | Self::TextTooLong
            | Self::ControlCharacter
            | Self::CommitNotTaken
            | Self::NoChanges
            | Self::ChangesNotTaken => RefusalKind::Malformed,
            Self::NotAllowed => RefusalKind::NotAllowed,
            Self::TooManyAttachments
            | Self::TooManyStuckReasons
            | Self::TooManySensitiveAreas
            | Self::TooManyJudgementCalls
            | Self::ChangeTooLarge
            | Self::TooManyBytes => RefusalKind::Count,
            Self::NoTaskHeld
            | Self::WorkerPending
            | Self::StartNotConfirmed
            | Self::MoveOutOfOrder
            | Self::AttachmentOfAnotherClaim
            | Self::AttachmentLabel
            | Self::AttachmentUsed
            | Self::NoSuchChange
            | Self::RiskBelowMinimum
            | Self::RiskLowered
            | Self::HeadNotACommit
            | Self::NoBase
            | Self::BaseNotAnAncestor
            | Self::BaseNotTheHeadBelow
            | Self::ChangeBelowNotImplemented => RefusalKind::OutOfOrder,
            Self::Stopping | Self::NotFetched => RefusalKind::TryAgain,
            Self::Unspecified | Self::CoordinatorFailed => RefusalKind::CoordinatorsFault,
        }
    }

    /// The status that refuses a call for this reason, with the reason in words as its message.
    #[must_use]
    pub fn status(self) -> Status {
        Refusal::from(self).status()
    }
}

impl From<RefusalReason> for Refusal {
    fn from(reason: RefusalReason) -> Self {
        Self {
            reason: reason.into(),
            field: None,
            accepted_next: Vec::new(),
            wait_ms: None,
            change: None,
        }
    }
}

impl Refusal {
    /// The Refusal of a request for one of its fields.
    #[must_use]
    pub fn of_field(field: &'static str) -> Self {
        Self::from(RefusalReason::Field).naming(field)
    }

    /// The same Refusal, naming the field that failed.
    #[must_use]
    pub fn naming(self, field: &'static str) -> Self {
        Self {
            field: Some(field.into()),
            ..self
        }
    }

    /// The same Refusal, naming a Change by its key.
    #[must_use]
    pub fn of_change(self, key: impl Into<String>) -> Self {
        Self {
            change: Some(key.into()),
            ..self
        }
    }

    /// The same Refusal, naming the Moves that would be accepted.
    #[must_use]
    pub fn accepting(self, moves: impl IntoIterator<Item = Move>) -> Self {
        Self {
            accepted_next: moves.into_iter().map(Into::into).collect(),
            ..self
        }
    }

    /// The same Refusal, saying how long to wait. A part of a millisecond counts as a whole one.
    #[must_use]
    pub fn after(self, wait: Duration) -> Self {
        let wait_ms = wait.as_nanos().div_ceil(NANOSECONDS_IN_A_MILLISECOND);
        Self {
            wait_ms: Some(u64::try_from(wait_ms).unwrap_or(u64::MAX)),
            ..self
        }
    }

    /// How long to wait before the same call can be accepted, when the Refusal says so.
    #[must_use]
    pub fn wait(&self) -> Option<Duration> {
        self.wait_ms.map(Duration::from_millis)
    }

    /// Reads the detail of an error status. None when there is none, or none this build knows.
    #[must_use]
    pub fn from_status(status: &Status) -> Option<Self> {
        Self::decode(status.details())
            .ok()
            .filter(|refusal| refusal.reason() != RefusalReason::Unspecified)
    }

    /// The status that carries this Refusal as its detail, with the reason in words as its
    /// message.
    #[must_use]
    pub fn status(&self) -> Status {
        self.status_saying(self.to_string())
    }

    /// The status that carries this Refusal as its detail, with a message of the caller's own.
    #[must_use]
    pub fn status_saying(&self, message: impl Into<String>) -> Status {
        let code = self.reason().kind().code();
        Status::with_details(code, message, self.encode_to_vec().into())
    }
}

impl fmt::Display for Refusal {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self.reason() {
            RefusalReason::Unspecified => "no reason was given",
            RefusalReason::Version => {
                "the Coordinator does not speak the protocol version of this call: the Worker \
                 must be recreated"
            }
            RefusalReason::NotGrpc => "the request is not a gRPC call",
            RefusalReason::NotOneMessage => "the request is not exactly one whole message",
            RefusalReason::NotProtobuf => "the request is not a valid protobuf message",
            RefusalReason::NotCanonical => {
                "the request has an unknown field or is not in its canonical encoding"
            }
            RefusalReason::Field => "a field does not hold what it should",
            RefusalReason::Stopping => "the Coordinator is stopping",
            RefusalReason::CoordinatorFailed => "the Coordinator failed, and its log says why",
            RefusalReason::NotAllowed => "this Worker may not name that Task or Attachment",
            RefusalReason::NoTaskHeld => {
                "this Worker holds no Task: `brig-worker next` asks for one"
            }
            RefusalReason::WorkerPending => "the host side has not finished making this Worker",
            RefusalReason::TextTooLong => "a text is longer than it may be",
            RefusalReason::ControlCharacter => {
                "a text has a control character other than newline and tab"
            }
            RefusalReason::CommitNotTaken => "the Coordinator takes no commit from this Worker",
            RefusalReason::TooManyAttachments => {
                "this Worker has added as many Attachments to the Task as it may"
            }
            RefusalReason::StartNotConfirmed => {
                "the Task is not started: `brig-worker next` starts it"
            }
            RefusalReason::MoveOutOfOrder => "the Stage of the Task does not accept this Move",
            RefusalReason::AttachmentOfAnotherClaim => {
                "the Attachment was not written under this Worker's Claim on the Task"
            }
            RefusalReason::AttachmentLabel => {
                "the Attachment does not have the label this Move needs"
            }
            RefusalReason::AttachmentUsed => "an earlier Move named the Attachment already",
            RefusalReason::TooManyCalls => "this Worker makes calls faster than it may",
            RefusalReason::TooManyStuckReasons => {
                "this Worker has given as many reasons for being stuck on the Task as it may"
            }
            RefusalReason::NoSuchChange => "the Task has no Change with that key",
            RefusalReason::NoChanges => {
                "the plan of a pull-request Task has to list the Changes the work is split into"
            }
            RefusalReason::ChangesNotTaken => "the plan lists Changes, and a report Task has none",
            RefusalReason::RiskBelowMinimum => {
                "the Risk Level of a Change is below the Task's minimum"
            }
            RefusalReason::RiskLowered => {
                "the Risk Level is lower than the one the Change has, and it can only be raised"
            }
            RefusalReason::TooManySensitiveAreas => {
                "the Change has as many custom Sensitive Areas as it may"
            }
            RefusalReason::TooManyJudgementCalls => {
                "the Change has as many Judgement Calls as it may"
            }
            RefusalReason::NotFetched => {
                "the Coordinator could not fetch the head from this Sandbox"
            }
            RefusalReason::HeadNotACommit => "the head is not a commit",
            RefusalReason::NoBase => {
                "the first Change needs the commit its own diff starts from: `--base` names it"
            }
            RefusalReason::BaseNotAnAncestor => {
                "the base is not a commit that the head is built on"
            }
            RefusalReason::BaseNotTheHeadBelow => {
                "the base has to be the recorded head of the Change below"
            }
            RefusalReason::ChangeBelowNotImplemented => {
                "the Change below has to be implemented first"
            }
            RefusalReason::ChangeTooLarge => {
                "the Change is larger than the Coordinator can read in time: split it"
            }
            RefusalReason::TooManyBytes => {
                "the commits of one Claim may take 1 GiB in all: take large files out of them, or \
                 say you are stuck"
            }
        })?;
        if let Some(field) = &self.field {
            write!(formatter, ": `{field}`")?;
        }
        if let Some(change) = &self.change {
            write!(formatter, ": Change `{change}`")?;
        }
        if let Some(wait_ms) = self.wait_ms {
            write!(formatter, ": wait {wait_ms} ms")?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LONGEST_DETAIL: usize = 4096;

    fn every_reason() -> impl Iterator<Item = RefusalReason> {
        (1..).map_while(|number| RefusalReason::try_from(number).ok())
    }

    #[test]
    fn every_reason_travels_in_its_status_and_fits() {
        let last = every_reason().last();
        assert_eq!(last, Some(RefusalReason::TooManyBytes));
        for reason in every_reason() {
            let status = reason.status();
            assert_eq!(Refusal::from_status(&status), Some(reason.into()));
            assert_eq!(status.code(), reason.kind().code());
            assert!(status.details().len() <= LONGEST_DETAIL, "{reason:?}");
        }
    }

    #[test]
    fn only_out_of_order_and_count_need_their_detail_to_be_told() {
        for kind in every_reason().map(RefusalReason::kind) {
            let told = RefusalKind::without_detail(kind.code());
            let expected = match kind {
                RefusalKind::OutOfOrder => RefusalKind::Version,
                RefusalKind::Count => RefusalKind::Rate,
                kind => kind,
            };
            assert_eq!(told, expected);
        }
    }

    #[test]
    fn the_field_that_failed_is_carried_and_named() {
        let refusal = Refusal::of_field("task_id");
        let status = refusal.status();
        assert_eq!(status.code(), Code::InvalidArgument);
        let read = Refusal::from_status(&status).unwrap();
        assert_eq!(read, refusal);
        assert_eq!(
            read.to_string(),
            "a field does not hold what it should: `task_id`"
        );
    }

    #[test]
    fn the_change_that_failed_is_carried_and_named() {
        let refusal = Refusal::of_field("chosen").of_change("api");
        let read = Refusal::from_status(&refusal.status()).unwrap();
        assert_eq!(read, refusal);
        assert_eq!(
            read.to_string(),
            "a field does not hold what it should: `chosen`: Change `api`"
        );
    }

    #[test]
    fn the_moves_accepted_next_are_carried() {
        let refusal = Refusal::from(RefusalReason::MoveOutOfOrder).accepting([Move::Report]);
        let read = Refusal::from_status(&refusal.status()).unwrap();
        assert_eq!(read, refusal);
        assert_eq!(read.accepted_next().collect::<Vec<_>>(), [Move::Report]);
    }

    #[test]
    fn the_wait_is_carried_and_never_shorter_than_it_is() {
        let too_many_calls = Refusal::from(RefusalReason::TooManyCalls);
        for (microseconds, wait_ms) in [(1, 1), (1_000, 1), (1_001, 2), (60_000_000, 60_000)] {
            let refusal = too_many_calls
                .clone()
                .after(Duration::from_micros(microseconds));
            let status = refusal.status();
            assert_eq!(status.code(), Code::ResourceExhausted);
            let read = Refusal::from_status(&status).unwrap();
            assert_eq!(read.wait(), Some(Duration::from_millis(wait_ms)));
            let expected = format!("this Worker makes calls faster than it may: wait {wait_ms} ms");
            assert_eq!(read.to_string(), expected);
        }
        assert_eq!(too_many_calls.wait(), None);
    }

    #[test]
    fn a_status_without_a_detail_this_build_knows_has_none() {
        let unknown = Refusal {
            reason: 1_000,
            ..Default::default()
        };
        for details in [Vec::new(), b"\xff".to_vec(), unknown.encode_to_vec()] {
            let status = Status::with_details(Code::Internal, "", details.into());
            assert_eq!(Refusal::from_status(&status), None);
        }
    }
}
