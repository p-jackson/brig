use brig_proto::worker::{Refusal, RefusalReason};

use crate::NotAName;
use crate::reason::LONGEST_REASON;
use crate::task::{LONGEST_DESCRIPTION, LONGEST_TITLE};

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
    /// A document has nothing in it.
    #[error("`text` is blank")]
    BlankText,
    /// A document is over its cap.
    #[error("`text` is too long: it holds {found} bytes and may hold {most}")]
    TextTooLong {
        /// The most bytes it may hold.
        most: u32,
        /// How many it holds.
        found: usize,
    },
    /// A document is not plain text.
    #[error("`text` has a control character other than newline and tab")]
    ControlCharacter,
    /// A report Move carries a commit from a Worker the Coordinator takes none from.
    #[error("`commit` is set and no commit is taken from this Worker")]
    CommitNotTaken,
}

impl Malformed {
    /// The field that failed, as the message calls it.
    #[must_use]
    pub fn field(&self) -> &'static str {
        match self {
            Self::Name { field, .. }
            | Self::Time { field }
            | Self::Unspecified { field }
            | Self::Count { field, .. } => field,
            Self::Title => "title",
            Self::Description | Self::NothingDescribed => "description",
            Self::Ticket => "ticket",
            Self::PartOfNoTicket => "is_part_of_ticket",
            Self::NoRepository => "repository",
            Self::Reason => "reason",
            Self::BlankText | Self::TextTooLong { .. } | Self::ControlCharacter => "text",
            Self::CommitNotTaken => "commit",
        }
    }
}

impl From<&Malformed> for Refusal {
    fn from(malformed: &Malformed) -> Self {
        let reason = match malformed {
            Malformed::TextTooLong { .. } => RefusalReason::TextTooLong,
            Malformed::ControlCharacter => RefusalReason::ControlCharacter,
            Malformed::CommitNotTaken => RefusalReason::CommitNotTaken,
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
        for malformed in [
            Malformed::Title,
            Malformed::Description,
            Malformed::NothingDescribed,
            Malformed::Ticket,
            Malformed::PartOfNoTicket,
            Malformed::NoRepository,
            Malformed::Reason,
            Malformed::BlankText,
            Malformed::TextTooLong { most: 1, found: 2 },
            Malformed::ControlCharacter,
            Malformed::CommitNotTaken,
        ] {
            let field = format!("`{}` ", malformed.field());
            assert!(malformed.to_string().starts_with(&field), "{malformed}");
            let refusal = Refusal::from(&malformed);
            assert_eq!(refusal.field.as_deref(), Some(malformed.field()));
        }
    }
}
