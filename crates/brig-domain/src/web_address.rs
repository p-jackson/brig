use crate::{GitHubRepository, Ticket};

/// An address that Brig put together from parts it parsed, which is all that the board links to
/// outside itself. Nothing makes one of a text.
///
/// Each part holds only letters, digits, `-`, `_` and `.`, and is never `.` or `..`, so none of them
/// has to be encoded and none can lead elsewhere.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WebAddress {
    address: String,
    site: &'static str,
}

impl WebAddress {
    pub(crate) fn on_github(repository: &GitHubRepository, kind: &str, number: u32) -> Self {
        Self {
            address: format!("https://github.com/{repository}/{kind}/{number}"),
            site: "GitHub",
        }
    }

    pub(crate) fn in_linear(workspace: &str, ticket: &Ticket) -> Self {
        Self {
            address: format!("https://linear.app/{workspace}/issue/{ticket}"),
            site: "Linear",
        }
    }

    /// The address as text.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.address
    }

    /// The name of the site it is on.
    #[must_use]
    pub const fn site(&self) -> &'static str {
        self.site
    }
}
