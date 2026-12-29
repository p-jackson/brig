use std::fmt;

use prost::Message;
use tonic::{Code, Status};

use crate::worker::{Move, Refusal, RefusalReason};

/// The kind of a Refusal, which decides its gRPC status.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RefusalKind {
    /// No token, a wrong token or another port's token.
    Identity,
    /// A call the port does not serve, or a compressed request.
    UnknownCall,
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
            Code::ResourceExhausted => Self::Count,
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
            Self::Count => Code::ResourceExhausted,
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
            Self::Version => RefusalKind::Version,
            Self::NotGrpc
            | Self::NotOneMessage
            | Self::NotProtobuf
            | Self::NotCanonical
            | Self::Field
            | Self::TextTooLong
            | Self::ControlCharacter
            | Self::CommitNotTaken => RefusalKind::Malformed,
            Self::NotAllowed => RefusalKind::NotAllowed,
            Self::TooManyAttachments => RefusalKind::Count,
            Self::NoTaskHeld
            | Self::WorkerPending
            | Self::StartNotConfirmed
            | Self::MoveOutOfOrder
            | Self::AttachmentOfAnotherClaim
            | Self::AttachmentLabel
            | Self::AttachmentUsed => RefusalKind::OutOfOrder,
            Self::Stopping => RefusalKind::TryAgain,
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

    /// The same Refusal, naming the Moves that would be accepted.
    #[must_use]
    pub fn accepting(self, moves: impl IntoIterator<Item = Move>) -> Self {
        Self {
            accepted_next: moves.into_iter().map(Into::into).collect(),
            ..self
        }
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
        })?;
        match &self.field {
            Some(field) => write!(formatter, ": `{field}`"),
            None => Ok(()),
        }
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
        assert_eq!(every_reason().last(), Some(RefusalReason::AttachmentUsed));
        for reason in every_reason() {
            let status = reason.status();
            assert_eq!(Refusal::from_status(&status), Some(reason.into()));
            assert_eq!(status.code(), reason.kind().code());
            assert!(status.details().len() <= LONGEST_DETAIL, "{reason:?}");
        }
    }

    #[test]
    fn only_out_of_order_needs_its_detail_to_be_told() {
        for kind in every_reason().map(RefusalReason::kind) {
            let told = RefusalKind::without_detail(kind.code());
            if kind == RefusalKind::OutOfOrder {
                assert_eq!(told, RefusalKind::Version);
            } else {
                assert_eq!(told, kind);
            }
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
    fn the_moves_accepted_next_are_carried() {
        let refusal = Refusal::from(RefusalReason::MoveOutOfOrder).accepting([Move::Report]);
        let read = Refusal::from_status(&refusal.status()).unwrap();
        assert_eq!(read, refusal);
        assert_eq!(read.accepted_next().collect::<Vec<_>>(), [Move::Report]);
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
