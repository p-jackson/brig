use std::fmt;

use prost::Message;
use tonic::{Code, Status};

use crate::worker::{Refusal, RefusalReason};

/// The kind of a Refusal, which decides its gRPC status.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RefusalKind {
    /// No token, a wrong token or another port's token.
    Identity,
    /// A call the port does not serve.
    UnknownCall,
    /// The protocol version is missing or not supported.
    Version,
    /// A message that is too long.
    Size,
    /// A request that is not what it should be.
    Malformed,
    /// A Task the caller may not name.
    NotAllowed,
    /// A call that cannot be accepted where the caller stands now.
    OutOfOrder,
    /// A bug or a database error.
    CoordinatorsFault,
}

impl RefusalKind {
    /// The kind of an answer that carries no detail.
    #[must_use]
    pub fn without_detail(code: Code) -> Self {
        match code {
            Code::Unauthenticated => Self::Identity,
            Code::Unimplemented => Self::UnknownCall,
            Code::FailedPrecondition => Self::Version,
            Code::OutOfRange => Self::Size,
            Code::InvalidArgument => Self::Malformed,
            Code::PermissionDenied => Self::NotAllowed,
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
            Self::OutOfOrder => "out of order",
            Self::CoordinatorsFault => "Coordinator's fault",
        })
    }
}

impl RefusalReason {
    /// The kind the reason belongs to.
    #[must_use]
    pub fn kind(self) -> RefusalKind {
        match self {
            Self::NotAllowed => RefusalKind::NotAllowed,
            Self::NoTaskHeld | Self::WorkerPending => RefusalKind::OutOfOrder,
            Self::Unspecified | Self::CoordinatorFailed => RefusalKind::CoordinatorsFault,
        }
    }

    /// The status that refuses a call for this reason, with the reason in words as its message.
    #[must_use]
    pub fn status(self) -> Status {
        let refusal = Refusal {
            reason: self.into(),
        };
        let details = refusal.encode_to_vec().into();
        Status::with_details(self.kind().code(), refusal.to_string(), details)
    }
}

impl Refusal {
    /// Reads the detail of an error status. None when there is none, or none this build knows.
    #[must_use]
    pub fn from_status(status: &Status) -> Option<Self> {
        Self::decode(status.details())
            .ok()
            .filter(|refusal| refusal.reason() != RefusalReason::Unspecified)
    }
}

impl fmt::Display for Refusal {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self.reason() {
            RefusalReason::Unspecified => "no reason was given",
            RefusalReason::CoordinatorFailed => "the Coordinator failed, and its log says why",
            RefusalReason::NotAllowed => "this Worker may not name that Task",
            RefusalReason::NoTaskHeld => {
                "this Worker holds no Task: `brig-worker next` asks for one"
            }
            RefusalReason::WorkerPending => "the host side has not finished making this Worker",
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_reason_travels_in_its_status() {
        for (reason, code) in [
            (RefusalReason::CoordinatorFailed, Code::Internal),
            (RefusalReason::NotAllowed, Code::PermissionDenied),
            (RefusalReason::NoTaskHeld, Code::FailedPrecondition),
            (RefusalReason::WorkerPending, Code::FailedPrecondition),
        ] {
            let status = reason.status();
            assert_eq!(status.code(), code);
            let read = Refusal::from_status(&status).unwrap();
            assert_eq!(read.reason(), reason);
            assert_eq!(status.message(), read.to_string());
        }
    }

    #[test]
    fn a_status_without_a_detail_this_build_knows_has_none() {
        let unknown = Refusal { reason: 1_000 };
        for details in [Vec::new(), b"\xff".to_vec(), unknown.encode_to_vec()] {
            let status = Status::with_details(Code::Internal, "", details.into());
            assert_eq!(Refusal::from_status(&status), None);
        }
    }
}
