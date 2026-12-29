use std::fmt;
use std::str::FromStr;

use brig_proto::host::{CreateProjectRequest, RenameProjectRequest};

use crate::Malformed;
use crate::name::{NotAName, checked_name};

/// The name of a Project, which is all a Project is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectName(String);

impl ProjectName {
    /// The name as text.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }

    pub(crate) fn from_field(field: &'static str, value: &str) -> Result<Self, Malformed> {
        value
            .parse()
            .map_err(|reason| Malformed::Name { field, reason })
    }
}

impl FromStr for ProjectName {
    type Err = NotAName;

    fn from_str(text: &str) -> Result<Self, NotAName> {
        checked_name(text).map(Self)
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
