use std::fmt;
use std::time::Duration;

use prost::Message;
use tonic::{Code, Status};

use crate::worker::{CausesOfChange, Move, Refusal, RefusalReason, Reviewer};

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
            | Self::ChangesNotTaken
            | Self::BranchIsAWholeRef => RefusalKind::Malformed,
            Self::NotAllowed => RefusalKind::NotAllowed,
            Self::TooManyAttachments
            | Self::TooManyStuckReasons
            | Self::TooManySensitiveAreas
            | Self::TooManyJudgementCalls
            | Self::ChangeTooLarge
            | Self::TooManyBytes
            | Self::TooManyChanges => RefusalKind::Count,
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
            | Self::ChangeBelowNotImplemented
            | Self::ChangeNotImplemented
            | Self::CommitNotTheHead
            | Self::ChecksNotPassed
            | Self::ReviewMissing
            | Self::VerdictAccepted
            | Self::ChangeLeftOut
            | Self::CommitLeftOut
            | Self::CauseForReview
            | Self::NoCauseForReview
            | Self::ValueLeftOut
            | Self::ChangeDropped
            | Self::BaseHoldsAnotherChange
            | Self::ChangeNotOpened
            | Self::HeadNotJudged
            | Self::PullRequestElsewhere
            | Self::SentBack => RefusalKind::OutOfOrder,
            Self::Stopping | Self::NotFetched => RefusalKind::TryAgain,
            Self::Unspecified | Self::CoordinatorFailed => RefusalKind::CoordinatorsFault,
        }
    }

    /// The status that refuses a call for this reason, with the reason in words as its message.
    #[must_use]
    pub fn status(self) -> Status {
        Refusal::from(self).status()
    }

    #[expect(clippy::too_many_lines, reason = "it is one arm for each reason")]
    fn in_words(self) -> &'static str {
        match self {
            Self::Unspecified => "no reason was given",
            Self::Version => {
                "the Coordinator does not speak the protocol version of this call: the Worker \
                 must be recreated"
            }
            Self::NotGrpc => "the request is not a gRPC call",
            Self::NotOneMessage => "the request is not exactly one whole message",
            Self::NotProtobuf => "the request is not a valid protobuf message",
            Self::NotCanonical => {
                "the request has an unknown field or is not in its canonical encoding"
            }
            Self::Field => "a field does not hold what it should",
            Self::Stopping => "the Coordinator is stopping",
            Self::CoordinatorFailed => "the Coordinator failed, and its log says why",
            Self::NotAllowed => "this Worker may not name that Task or Attachment",
            Self::NoTaskHeld => "this Worker holds no Task: `brig-worker next` asks for one",
            Self::WorkerPending => "the host side has not finished making this Worker",
            Self::TextTooLong => "a text is longer than it may be",
            Self::ControlCharacter => "a text has a control character other than newline and tab",
            Self::CommitNotTaken => {
                "the Coordinator takes no commit from a Worker with no Repository"
            }
            Self::TooManyAttachments => {
                "this Worker has added as many Attachments to the Task as it may"
            }
            Self::StartNotConfirmed => "the Task is not started: `brig-worker next` starts it",
            Self::MoveOutOfOrder => "the Stage of the Task does not accept this Move",
            Self::AttachmentOfAnotherClaim => {
                "the Attachment was not written under this Worker's Claim on the Task"
            }
            Self::AttachmentLabel => "the Attachment does not have the label this Move needs",
            Self::AttachmentUsed => {
                "an earlier Move named the Attachment already: attach the text again"
            }
            Self::TooManyCalls => "this Worker makes calls faster than it may",
            Self::TooManyStuckReasons => {
                "this Worker has given as many reasons for being stuck on the Task as it may"
            }
            Self::NoSuchChange => "the Task has no Change with that key",
            Self::NoChanges => {
                "the plan of a pull-request Task has to list the Changes the work is split into"
            }
            Self::ChangesNotTaken => "the plan lists Changes, and a report Task has none",
            Self::RiskBelowMinimum => "the Risk Level of a Change is below the Task's minimum",
            Self::RiskLowered => {
                "the Risk Level is lower than the one the Change has, and it can only be raised"
            }
            Self::TooManySensitiveAreas => {
                "the Change has as many custom Sensitive Areas as it may"
            }
            Self::TooManyJudgementCalls => "the Change has as many Judgement Calls as it may",
            Self::NotFetched => "the Coordinator could not fetch the commit from this Sandbox",
            Self::HeadNotACommit => "the id is not that of a commit",
            Self::NoBase => {
                "the first Change needs the commit its own diff starts from: `--base` names it"
            }
            Self::BaseNotAnAncestor => "the base is not a commit that the head is built on",
            Self::BaseNotTheHeadBelow => "the base has to be the recorded head of the Change below",
            Self::ChangeBelowNotImplemented => "the Change below has to be implemented first",
            Self::ChangeTooLarge => {
                "the Change is larger than the Coordinator can read in time: split it"
            }
            Self::TooManyBytes => {
                "the commits of one Claim may take 1 GiB in all: take large files out of them, or \
                 say you are stuck"
            }
            Self::ChangeNotImplemented => {
                "the Change has to be implemented first, on the head of the one below it"
            }
            Self::CommitNotTheHead => {
                "the commit is not the one the last implement Move on the Change named as its head"
            }
            Self::ChecksNotPassed => {
                "the checks of the Change have to pass on its head first, or to be none"
            }
            Self::ReviewMissing => "the Change needs the result of another review too",
            Self::VerdictAccepted => {
                "the Verdict on the Task is accepted, and it covers the Changes as they are"
            }
            Self::ChangeLeftOut => "the Verdict has to say something of every Change",
            Self::CommitLeftOut => "the Change is built, so the Verdict has to name its commit",
            Self::CauseForReview => {
                "the Verdict cannot be to open while there is a cause for the Operator's review"
            }
            Self::NoCauseForReview => {
                "there is no cause for the Operator's review: recommend to open, or say you are \
                 stuck when a doubt fits no cause"
            }
            Self::ValueLeftOut => {
                "the plan leaves out what was declared about the Change, and nothing is taken away"
            }
            Self::ChangeDropped => {
                "an earlier plan dropped the Change with that key: give this one another key"
            }
            Self::TooManyChanges => {
                "the plans for the Task have had as many Changes in all as they may: keep to those \
                 of the last one, or say you are stuck"
            }
            Self::BaseHoldsAnotherChange => {
                "the base holds commits that an earlier implement Move gave to a Change"
            }
            Self::ChangeNotOpened => "every Change the Verdict named needs its pull request",
            Self::HeadNotJudged => {
                "the pull request has to end at the commit the Verdict named for the Change"
            }
            Self::BranchIsAWholeRef => "a branch is named without `refs/heads/`: leave it out",
            Self::PullRequestElsewhere => {
                "the pull request is not in the Repository of the Task on github.com"
            }
            Self::SentBack => {
                "the Operator answered the last Verdict by sending the Task back, so read the \
                 feedback before the next Move"
            }
        }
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
            missing_reviews: Vec::new(),
            causes: Vec::new(),
            base: None,
            feedback_attachment_id: None,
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

    /// The same Refusal, naming the base to give.
    #[must_use]
    pub fn with_base(self, base: impl Into<String>) -> Self {
        Self {
            base: Some(base.into()),
            ..self
        }
    }

    /// The same Refusal, naming the Attachment that holds the Operator's feedback.
    #[must_use]
    pub fn with_feedback(self, attachment: i64) -> Self {
        Self {
            feedback_attachment_id: Some(attachment),
            ..self
        }
    }

    /// The same Refusal, naming the reviewers whose results are missing.
    #[must_use]
    pub fn without_reviews(self, missing: impl IntoIterator<Item = Reviewer>) -> Self {
        Self {
            missing_reviews: missing.into_iter().map(Into::into).collect(),
            ..self
        }
    }

    /// The same Refusal, listing the causes for the Operator's review.
    #[must_use]
    pub fn because_of(self, causes: impl IntoIterator<Item = CausesOfChange>) -> Self {
        Self {
            causes: causes.into_iter().collect(),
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
        formatter.write_str(self.reason().in_words())?;
        if let Some(field) = &self.field {
            write!(formatter, ": `{field}`")?;
        }
        let missing: Vec<_> = self.missing_reviews().map(in_words).collect();
        if !missing.is_empty() {
            write!(formatter, ": {}", missing.join(", "))?;
        }
        if let Some(change) = &self.change {
            write!(formatter, ": Change `{change}`")?;
        }
        if let Some(base) = &self.base {
            write!(formatter, ": the base to give is {base}")?;
        }
        if let Some(feedback) = self.feedback_attachment_id {
            write!(formatter, ": `brig-worker attachment {feedback}` prints it")?;
        }
        if let Some(wait_ms) = self.wait_ms {
            write!(formatter, ": wait {wait_ms} ms")?;
        }
        Ok(())
    }
}

fn in_words(reviewer: Reviewer) -> String {
    let name = reviewer.as_str_name().trim_start_matches("REVIEWER_");
    format!("`{}`", name.to_ascii_lowercase())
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
        assert_eq!(last, Some(RefusalReason::SentBack));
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
    fn the_feedback_to_read_is_carried_and_named() {
        let refusal = Refusal::from(RefusalReason::SentBack).with_feedback(7);
        let read = Refusal::from_status(&refusal.status()).unwrap();
        assert_eq!(read, refusal);
        let expected = ": `brig-worker attachment 7` prints it";
        assert!(read.to_string().ends_with(expected), "{read}");
    }

    #[test]
    fn the_base_to_give_is_carried_and_named() {
        let refusal = Refusal::from(RefusalReason::BaseHoldsAnotherChange).of_change("api");
        let refusal = refusal.with_base("0".repeat(40));
        let read = Refusal::from_status(&refusal.status()).unwrap();
        assert_eq!(read, refusal);
        let expected = format!(": Change `api`: the base to give is {}", "0".repeat(40));
        assert!(read.to_string().ends_with(&expected), "{read}");
    }

    #[test]
    fn the_reviews_that_are_missing_are_carried_and_named() {
        let missing = [Reviewer::Security, Reviewer::Interface];
        let refusal = Refusal::from(RefusalReason::ReviewMissing).of_change("api");
        let refusal = refusal.without_reviews(missing);
        let read = Refusal::from_status(&refusal.status()).unwrap();
        assert_eq!(read, refusal);
        assert_eq!(read.missing_reviews().collect::<Vec<_>>(), missing);
        assert_eq!(
            read.to_string(),
            "the Change needs the result of another review too: `security`, `interface`: Change \
             `api`"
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
