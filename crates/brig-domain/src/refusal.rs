use brig_proto::RefusalKind;

use crate::words::words;

/// What the row of a Refusal is kept under, beside the Worker: one of the kinds of Refusal, or of
/// the things that can go wrong with a connection to a Worker's port.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum RefusalRowKind {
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
    /// A Task or an Attachment the Worker may not name.
    NotAllowed,
    /// One more of something the Worker has as many of as it may.
    Count,
    /// A call that could not be accepted where the Worker stood.
    OutOfOrder,
    /// The same call may succeed when it is made again.
    TryAgain,
    /// A bug or a database error.
    CoordinatorsFault,
    /// A connection past the most a port takes.
    ConnectionOverCap,
    /// A connection that did not finish its HTTP/2 handshake in time.
    HandshakeTimeout,
    /// A connection dropped because the caller did not answer a keepalive ping.
    KeepaliveTimeout,
    /// A connection dropped because the caller flooded it with requests that had to be reset.
    ResetFlood,
    /// A connection that began with an HTTP/1.1 request, or with anything else that is not HTTP/2.
    Http1Request,
}

words!(host RefusalRowKind {
    Identity = "identity",
    UnknownCall = "unknown-call",
    Rate = "rate",
    Version = "version",
    Size = "size",
    Malformed = "malformed",
    NotAllowed = "not-allowed",
    Count = "count",
    OutOfOrder = "out-of-order",
    TryAgain = "try-again",
    CoordinatorsFault = "coordinators-fault",
    ConnectionOverCap = "connection-over-cap",
    HandshakeTimeout = "handshake-timeout",
    KeepaliveTimeout = "keepalive-timeout",
    ResetFlood = "reset-flood",
    Http1Request = "http1-request",
});

/// What a kind of Refusal says about the Worker.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RefusalGroup {
    /// The Worker is broken or steered.
    Boundary,
    /// Nothing: the factory loop works as it should.
    Loop,
    /// Nothing: the Coordinator failed.
    Own,
    /// A connection was in trouble, which an honest Worker's can be.
    ConnectionEvent,
}

words!(host RefusalGroup {
    Boundary = "boundary",
    Loop = "loop",
    Own = "own",
    ConnectionEvent = "connection-event",
});

impl RefusalRowKind {
    /// The group the kind belongs to.
    #[must_use]
    pub const fn group(self) -> RefusalGroup {
        match self {
            Self::Identity
            | Self::UnknownCall
            | Self::Rate
            | Self::Version
            | Self::Size
            | Self::Malformed
            | Self::NotAllowed
            | Self::Count => RefusalGroup::Boundary,
            Self::OutOfOrder | Self::TryAgain => RefusalGroup::Loop,
            Self::CoordinatorsFault => RefusalGroup::Own,
            Self::ConnectionOverCap
            | Self::HandshakeTimeout
            | Self::KeepaliveTimeout
            | Self::ResetFlood
            | Self::Http1Request => RefusalGroup::ConnectionEvent,
        }
    }
}

impl From<RefusalKind> for RefusalRowKind {
    fn from(kind: RefusalKind) -> Self {
        match kind {
            RefusalKind::Identity => Self::Identity,
            RefusalKind::UnknownCall => Self::UnknownCall,
            RefusalKind::Rate => Self::Rate,
            RefusalKind::Version => Self::Version,
            RefusalKind::Size => Self::Size,
            RefusalKind::Malformed => Self::Malformed,
            RefusalKind::NotAllowed => Self::NotAllowed,
            RefusalKind::Count => Self::Count,
            RefusalKind::OutOfOrder => Self::OutOfOrder,
            RefusalKind::TryAgain => Self::TryAgain,
            RefusalKind::CoordinatorsFault => Self::CoordinatorsFault,
        }
    }
}
