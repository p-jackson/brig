use std::fmt;
use std::str::FromStr;

use crate::Malformed;
use crate::name::{NotAName, checked_name};

/// The short name a Repository is registered under.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RepositoryName(String);

impl RepositoryName {
    pub(crate) fn from_field(field: &'static str, value: &str) -> Result<Self, Malformed> {
        value
            .parse()
            .map_err(|reason| Malformed::Name { field, reason })
    }
}

impl FromStr for RepositoryName {
    type Err = NotAName;

    fn from_str(text: &str) -> Result<Self, NotAName> {
        checked_name(text).map(Self)
    }
}

impl fmt::Display for RepositoryName {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}
