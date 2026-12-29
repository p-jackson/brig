use crate::NotAName;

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
}

impl Malformed {
    /// The field that failed, as the message calls it.
    #[must_use]
    pub fn field(&self) -> &'static str {
        match self {
            Self::Name { field, .. } | Self::Time { field } => field,
        }
    }
}
