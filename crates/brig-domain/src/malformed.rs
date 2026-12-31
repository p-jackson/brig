use brig_proto::LONGEST_HOLD;
use brig_proto::worker::{Refusal, RefusalReason};

use crate::change::{LONGEST_AREA_NAME, LONGEST_CHANGE_KEY};
use crate::commit::COMMIT_ID_DIGITS;
use crate::pull_request::LONGEST_PULL_REQUEST_URL;
use crate::reason::LONGEST_REASON;
use crate::repository::LONGEST_LINE;
use crate::task::{LONGEST_DESCRIPTION, LONGEST_TITLE};
use crate::watched_path::LONGEST_LABEL;
use crate::worker::{KIT_HASH_DIGITS, LONGEST_VERSION};
use crate::{AttachmentId, ChangeKey, NotABranchName, NotAName, NotAPattern, TaskId, TaskKey};

/// Why a message from the wire could not be converted into domain types.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum Malformed {
    /// A field that should hold a name does not.
    #[error("`{field}` is not a name: {reason}")]
    Name {
        /// The field, as the message calls it.
        field: &'static str,
        /// What a name is.
        reason: NotAName,
    },
    /// A field that should hold a time is outside the times there are.
    #[error("`{field}` is not a time")]
    Time {
        /// The field, as the message calls it.
        field: &'static str,
    },
    /// A field that should hold one line of text does not.
    #[error("`{field}` is not one line of 1 to {LONGEST_LINE} bytes")]
    Line {
        /// The field, as the message calls it.
        field: &'static str,
    },
    /// A field that should hold a path from the root holds another.
    #[error("`{field}` is not an absolute path")]
    NotAbsolute {
        /// The field, as the message calls it.
        field: &'static str,
    },
    /// A field that should hold one of a fixed list holds none of them.
    #[error("`{field}` is missing or not one this Coordinator knows")]
    Unspecified {
        /// The field, as the message calls it.
        field: &'static str,
    },
    /// A list is empty that should not be, or is too long.
    #[error("`{field}` holds {least} to {most} entries and not {found}")]
    Count {
        /// The field, as the message calls it.
        field: &'static str,
        /// The fewest it may hold.
        least: usize,
        /// The most it may hold.
        most: usize,
        /// How many it holds.
        found: usize,
    },
    /// The title is not one.
    #[error("`title` is not a title: a title is one line of 1 to {LONGEST_TITLE} bytes")]
    Title,
    /// The description is not one.
    #[error(
        "`description` is not a description: a description is text of 1 to {LONGEST_DESCRIPTION} \
         bytes"
    )]
    Description,
    /// Nothing says what the Task is about.
    #[error("`description` is missing: a Task with no Ticket needs one")]
    NothingDescribed,
    /// The Ticket identifier has neither of the two shapes.
    #[error(
        "`ticket` is not a Ticket identifier: write `ENG-123` for Linear or `owner/repo#12` for \
         GitHub"
    )]
    Ticket,
    /// The Task is marked as part of a Ticket and has none.
    #[error("`is_part_of_ticket` is set and there is no `ticket`")]
    PartOfNoTicket,
    /// A pull-request Task names no Repository.
    #[error("`repository` is missing: a pull-request Task names the one it is worked in")]
    NoRepository,
    /// The reason for a cancel or a release is not one.
    #[error("`reason` is not a reason: a reason is text of 1 to {LONGEST_REASON} bytes")]
    Reason,
    /// One of several Tasks of a call has no key.
    #[error("`key` is missing: each of several Tasks needs one")]
    NoKey,
    /// Two Tasks of a call have one key.
    #[error("`key` is that of another Task of the call too")]
    KeyTaken,
    /// A Task depends on a key that no Task of its call has.
    #[error("`depends_on_keys` names `{0}`, which is the key of no Task of the call")]
    UnknownKey(TaskKey),
    /// A Task depends on one of its call that is in another Project.
    #[error("`depends_on_keys` names `{0}`, which is in another Project")]
    KeyInAnotherProject(TaskKey),
    /// Tasks of a call depend on each other in a circle. Each key depends on the next, and the last
    /// on the first.
    #[error("`depends_on_keys` makes a cycle: {}", around(.0))]
    DependencyCycle(Vec<TaskKey>),
    /// An edit both adds a dependency and removes it.
    #[error("`no_longer_depends_on` names Task {0}, and so does `depends_on`")]
    DependencyAddedAndRemoved(TaskId),
    /// Two Tasks of a call come from one Follow-up.
    #[error("`follow_up` names {0}, and so does another Task of the call")]
    FollowUpTaken(AttachmentId),
    /// One of the Tasks of a call is refused.
    #[error("Task `{key}`: {reason}")]
    InTask {
        /// Its key.
        key: TaskKey,
        /// Why it is refused.
        reason: Box<Malformed>,
    },
    /// One of the Tasks of a call is refused, and it has no key to name it by.
    #[error("entry {position} of the call: {reason}")]
    InTaskAt {
        /// Its place in the call. The first is 1.
        position: usize,
        /// Why it is refused.
        reason: Box<Malformed>,
    },
    /// A Worker's Attachment has a label that only the host side gives.
    #[error("`label` is one that only the host side gives")]
    LabelNotTaken,
    /// A text has nothing in it.
    #[error("`{field}` is blank")]
    BlankText {
        /// The field, as the message calls it.
        field: &'static str,
    },
    /// A text is over its cap.
    #[error("`{field}` is too long: it holds {found} bytes and may hold {most}")]
    TextTooLong {
        /// The field, as the message calls it.
        field: &'static str,
        /// The most bytes it may hold.
        most: u32,
        /// How many it holds.
        found: usize,
    },
    /// A text is not plain text.
    #[error("`{field}` has a control character other than newline and tab")]
    ControlCharacter {
        /// The field, as the message calls it.
        field: &'static str,
    },
    /// A text is not one line of plain text.
    #[error("`{field}` has a line break or another control character")]
    NotOneLine {
        /// The field, as the message calls it.
        field: &'static str,
    },
    /// The key of a Change is not one.
    #[error(
        "`{field}` is not the key of a Change: a key is 1 to {LONGEST_CHANGE_KEY} bytes of \
         lower-case letters, digits and `-`, starting with a letter"
    )]
    ChangeKey {
        /// The field, as the message calls it.
        field: &'static str,
    },
    /// The name of a custom Sensitive Area is not one.
    #[error(
        "`custom_sensitive_areas` holds what is not a name of its own: a name is 1 to \
         {LONGEST_AREA_NAME} bytes of lower-case letters, digits and `-`, starting with a letter, \
         and is not on the fixed list"
    )]
    CustomArea,
    /// A list holds something twice.
    #[error("`{field}` holds the same thing twice")]
    Twice {
        /// The field, as the message calls it.
        field: &'static str,
    },
    /// A call that adds values to a Change has none.
    #[error("`risk_level` is missing, and so is every other value")]
    NothingDeclared,
    /// One of the Changes of a plan is refused.
    #[error("Change `{key}`: {reason}")]
    InChange {
        /// Its key.
        key: ChangeKey,
        /// Why it is refused.
        reason: Box<Malformed>,
    },
    /// A `Wait` is to be held for no time or for too long.
    #[error("`hold_ms` is not a time to hold a call for: it is 1 to {}", LONGEST_HOLD.as_millis())]
    Hold,
    /// A field that should hold the id of a commit does not.
    #[error(
        "`{field}` is not the id of a commit: an id is {COMMIT_ID_DIGITS} lower-case hex digits"
    )]
    CommitId {
        /// The field, as the message calls it.
        field: &'static str,
    },
    /// The address of a pull request is not one.
    #[error(
        "`url` is not the address of a pull request: it is \
         `https://github.com/<owner>/<repo>/pull/<number>` and nothing more, in at most \
         {LONGEST_PULL_REQUEST_URL} bytes"
    )]
    PullRequestUrl,
    /// The name of a branch is not one.
    #[error("`branch` is not the name of a branch: {0}")]
    BranchName(NotABranchName),
    /// A review other than that of the interface says that it could not run.
    #[error("`result` is that it could not run, which only the interface review may answer")]
    CouldNotRun,
    /// A Verdict names files to read of a Change that has none to read.
    #[error("`files` names some of a Change that has no commit or that nobody has to read")]
    NothingToRead,
    /// A Verdict states a cause that it does not state.
    #[error("`causes` holds one that a Verdict does not state")]
    CauseNotStated,
    /// A report Move carries a commit from a Worker the Coordinator takes none from.
    #[error("`commit` is set and no commit is taken from this Worker")]
    CommitNotTaken,
    /// The version of `brig-worker` does not have the shape of one.
    #[error(
        "`brig_worker_version` is not a version: a version is 1 to {LONGEST_VERSION} bytes of \
         printable ASCII without spaces"
    )]
    BrigWorkerVersion,
    /// The hash of the kit is not one.
    #[error("`kit_hash` is not a hash: a hash is {KIT_HASH_DIGITS} lower-case hex digits")]
    KitHash,
    /// The pattern of a Watched Path is not one.
    #[error("`pattern` is not a file path pattern: {0}")]
    Pattern(NotAPattern),
    /// A Repository is to get a Watched Path of its own that is a default.
    #[error("`pattern` is that of a default Watched Path, which can only be switched off or on")]
    IsADefault,
    /// The label of a Watched Path is not one.
    #[error("`label` is not a label: a label is one line of 1 to {LONGEST_LABEL} bytes")]
    WatchedPathLabel,
    /// A field that should hold the pattern of a default Watched Path does not.
    #[error("`{field}` is not the pattern of a default Watched Path")]
    NotADefault {
        /// The field, as the message calls it.
        field: &'static str,
    },
}

fn around(keys: &[TaskKey]) -> String {
    let keys: Vec<_> = keys
        .iter()
        .chain(keys.first())
        .map(TaskKey::to_string)
        .collect();
    keys.join(", ")
}

impl Malformed {
    pub(crate) fn in_task(self, key: Option<&TaskKey>) -> Self {
        match key {
            None => self,
            Some(key) => Self::InTask {
                key: key.clone(),
                reason: self.into(),
            },
        }
    }

    /// The field that failed, as the message calls it.
    #[must_use]
    pub fn field(&self) -> &'static str {
        match self {
            Self::Name { field, .. }
            | Self::Time { field }
            | Self::Line { field }
            | Self::NotAbsolute { field }
            | Self::Unspecified { field }
            | Self::Count { field, .. }
            | Self::BlankText { field }
            | Self::TextTooLong { field, .. }
            | Self::ControlCharacter { field }
            | Self::NotOneLine { field }
            | Self::ChangeKey { field }
            | Self::Twice { field }
            | Self::CommitId { field }
            | Self::NotADefault { field } => field,
            Self::Title => "title",
            Self::Description | Self::NothingDescribed => "description",
            Self::Ticket => "ticket",
            Self::PartOfNoTicket => "is_part_of_ticket",
            Self::NoRepository => "repository",
            Self::Reason => "reason",
            Self::NoKey | Self::KeyTaken => "key",
            Self::UnknownKey(_) | Self::KeyInAnotherProject(_) | Self::DependencyCycle(_) => {
                "depends_on_keys"
            }
            Self::DependencyAddedAndRemoved(_) => "no_longer_depends_on",
            Self::FollowUpTaken(_) => "follow_up",
            Self::InTask { reason, .. }
            | Self::InTaskAt { reason, .. }
            | Self::InChange { reason, .. } => reason.field(),
            Self::CustomArea => "custom_sensitive_areas",
            Self::NothingDeclared => "risk_level",
            Self::LabelNotTaken | Self::WatchedPathLabel => "label",
            Self::Pattern(_) | Self::IsADefault => "pattern",
            Self::Hold => "hold_ms",
            Self::PullRequestUrl => "url",
            Self::BranchName(_) => "branch",
            Self::CouldNotRun => "result",
            Self::NothingToRead => "files",
            Self::CauseNotStated => "causes",
            Self::CommitNotTaken => "commit",
            Self::BrigWorkerVersion => "brig_worker_version",
            Self::KitHash => "kit_hash",
        }
    }
}

impl From<&Malformed> for Refusal {
    fn from(malformed: &Malformed) -> Self {
        let reason = match malformed {
            Malformed::InChange { key, reason } => {
                return Self::from(&**reason).of_change(key.as_str());
            }
            Malformed::TextTooLong { .. } => RefusalReason::TextTooLong,
            Malformed::ControlCharacter { .. } => RefusalReason::ControlCharacter,
            Malformed::CommitNotTaken => RefusalReason::CommitNotTaken,
            Malformed::BranchName(NotABranchName::WholeRef) => RefusalReason::BranchIsAWholeRef,
            _ => RefusalReason::Field,
        };
        Self::from(reason).naming(malformed.field())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_message_names_the_field_that_failed() {
        let key: TaskKey = "a".parse().unwrap();
        for malformed in [
            Malformed::NoKey,
            Malformed::KeyTaken,
            Malformed::UnknownKey(key.clone()),
            Malformed::KeyInAnotherProject(key.clone()),
            Malformed::DependencyCycle(vec![key]),
            Malformed::DependencyAddedAndRemoved(TaskId(1)),
            Malformed::FollowUpTaken(AttachmentId(1)),
            Malformed::Title,
            Malformed::Description,
            Malformed::NothingDescribed,
            Malformed::Ticket,
            Malformed::PartOfNoTicket,
            Malformed::NoRepository,
            Malformed::Reason,
            Malformed::LabelNotTaken,
            Malformed::BlankText { field: "text" },
            Malformed::TextTooLong {
                field: "text",
                most: 1,
                found: 2,
            },
            Malformed::ControlCharacter { field: "text" },
            Malformed::NotOneLine { field: "chosen" },
            Malformed::ChangeKey { field: "change" },
            Malformed::CustomArea,
            Malformed::Twice {
                field: "sensitive_areas",
            },
            Malformed::NothingDeclared,
            Malformed::Hold,
            Malformed::CommitId { field: "head" },
            Malformed::PullRequestUrl,
            Malformed::BranchName(NotABranchName::Shape),
            Malformed::BranchName(NotABranchName::WholeRef),
            Malformed::CouldNotRun,
            Malformed::NothingToRead,
            Malformed::CauseNotStated,
            Malformed::CommitNotTaken,
            Malformed::BrigWorkerVersion,
            Malformed::KitHash,
            Malformed::Pattern(NotAPattern::Length),
            Malformed::IsADefault,
            Malformed::WatchedPathLabel,
            Malformed::NotADefault {
                field: "switch_off",
            },
        ] {
            let field = format!("`{}` ", malformed.field());
            assert!(malformed.to_string().starts_with(&field), "{malformed}");
            let refusal = Refusal::from(&malformed);
            assert_eq!(refusal.field.as_deref(), Some(malformed.field()));
        }
    }
}
