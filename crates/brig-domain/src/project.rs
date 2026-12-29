use std::fmt;
use std::str::FromStr;

use brig_proto::host::{CreateProjectRequest, RenameProjectRequest};

use crate::Malformed;

const LONGEST_NAME: usize = 48;

/// A text that is not the name of anything.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error(
    "a name is 1 to {LONGEST_NAME} bytes of lower-case letters, digits and `-`, starting with a \
     letter"
)]
pub struct NotAName;

/// The name of a Project, which is all a Project is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectName(String);

impl ProjectName {
    /// The name as text.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }

    fn from_field(field: &'static str, value: &str) -> Result<Self, Malformed> {
        value
            .parse()
            .map_err(|reason| Malformed::Name { field, reason })
    }
}

impl FromStr for ProjectName {
    type Err = NotAName;

    fn from_str(text: &str) -> Result<Self, NotAName> {
        let is_name = text.len() <= LONGEST_NAME
            && text.starts_with(|first: char| first.is_ascii_lowercase())
            && text
                .bytes()
                .all(|byte| matches!(byte, b'a'..=b'z' | b'0'..=b'9' | b'-'));
        if is_name {
            Ok(Self(text.to_owned()))
        } else {
            Err(NotAName)
        }
    }
}

impl fmt::Display for ProjectName {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

impl TryFrom<CreateProjectRequest> for ProjectName {
    type Error = Malformed;

    fn try_from(request: CreateProjectRequest) -> Result<Self, Malformed> {
        Self::from_field("name", &request.name)
    }
}

/// A Project's present name and the one it is to get.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectRename {
    /// The name the Project has.
    pub old_name: ProjectName,
    /// The name it is to get.
    pub new_name: ProjectName,
}

impl TryFrom<RenameProjectRequest> for ProjectRename {
    type Error = Malformed;

    fn try_from(request: RenameProjectRequest) -> Result<Self, Malformed> {
        Ok(Self {
            old_name: ProjectName::from_field("old_name", &request.old_name)?,
            new_name: ProjectName::from_field("new_name", &request.new_name)?,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_is_letters_digits_and_hyphens_after_a_letter() {
        let longest = "a".repeat(48);
        for name in ["a", "z9", "web-site-2", "a-", &longest] {
            assert_eq!(name.parse::<ProjectName>().unwrap().as_str(), name);
        }
    }

    #[test]
    fn anything_else_is_not_a_name() {
        let too_long = "a".repeat(49);
        for text in [
            "", "-a", "9a", "Web", "wEb", "we b", "web_site", "web.site", "web\n", "wéb", "é",
            &too_long,
        ] {
            assert_eq!(text.parse::<ProjectName>(), Err(NotAName), "{text:?}");
        }
    }

    #[test]
    fn a_refusal_names_the_field_that_failed() {
        let rename = |old_name: &str, new_name: &str| {
            ProjectRename::try_from(RenameProjectRequest {
                old_name: old_name.into(),
                new_name: new_name.into(),
            })
        };
        let refused = |field| {
            let reason = NotAName;
            Err(Malformed::Name { field, reason })
        };
        assert_eq!(rename("Web", "site"), refused("old_name"));
        assert_eq!(rename("web", ""), refused("new_name"));
        assert!(rename("web", "site").is_ok());
    }
}
