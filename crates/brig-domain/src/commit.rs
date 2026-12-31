use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};

use crate::Malformed;

pub const COMMIT_ID_DIGITS: usize = 40;

/// The id of a commit, in full.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct CommitId(String);

/// A text that is not the id of a commit.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("a commit id is {COMMIT_ID_DIGITS} lower-case hex digits")]
pub struct NotACommitId;

impl CommitId {
    /// The id as text.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }

    pub(crate) fn from_field(field: &'static str, text: &str) -> Result<Self, Malformed> {
        text.parse()
            .map_err(|NotACommitId| Malformed::CommitId { field })
    }
}

impl FromStr for CommitId {
    type Err = NotACommitId;

    fn from_str(text: &str) -> Result<Self, NotACommitId> {
        let is_one = text.len() == COMMIT_ID_DIGITS
            && text
                .bytes()
                .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'));
        is_one.then(|| Self(text.into())).ok_or(NotACommitId)
    }
}

impl fmt::Display for CommitId {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_commit_id_is_forty_lower_case_hex_digits() {
        let id = "0123456789abcdef0123456789abcdef01234567";
        assert_eq!(id.parse::<CommitId>().unwrap().as_str(), id);
        for not_one in [
            String::new(),
            "HEAD".into(),
            id[..39].into(),
            format!("{id}8"),
            format!("{id}{}", "0".repeat(24)),
            id.to_uppercase(),
            id.replace('0', "g"),
            id.replacen('0', "-", 1),
            format!("{}\n", &id[..39]),
            format!("{}é", &id[..38]),
        ] {
            assert_eq!(not_one.parse::<CommitId>(), Err(NotACommitId), "{not_one}");
        }
    }
}
