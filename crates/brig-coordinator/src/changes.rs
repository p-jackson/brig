use brig_domain::ProjectName;
use jiff::Timestamp;
use serde::{Deserialize, Serialize};

use crate::StoreError;

/// A way the host side reaches the Coordinator.
#[derive(Debug, Clone, Copy, PartialEq, Eq, sqlx::Type)]
#[sqlx(rename_all = "snake_case")]
pub enum Door {
    /// The board.
    Board,
    /// The unix socket, which the host CLI uses.
    Socket,
}

/// One entry in the record of host-side changes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HostSideChange {
    /// When the change was made.
    pub at: Timestamp,
    /// The door it came through.
    pub door: Door,
    /// What was changed.
    pub change: Change,
}

/// What a host-side change did. Names are the ones of that time.
///
/// The record keeps it as JSON for good, so a variant or a field that was released keeps its name.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Change {
    /// A Project was created.
    ProjectCreated {
        /// The name it was given.
        name: String,
    },
    /// A Project was renamed.
    ProjectRenamed {
        /// The name it had.
        old_name: String,
        /// The name it got.
        new_name: String,
    },
}

/// Why a host-side change was not made. Nothing is recorded then.
#[derive(Debug, thiserror::Error)]
pub enum ChangeError {
    /// No Project has this name.
    #[error("there is no Project named `{0}`")]
    UnknownProject(ProjectName),
    /// A Project has this name already.
    #[error("there is already a Project named `{0}`")]
    ProjectNameTaken(ProjectName),
    /// The database failed.
    #[error(transparent)]
    Store(#[from] StoreError),
}

impl From<sqlx::Error> for ChangeError {
    fn from(error: sqlx::Error) -> Self {
        Self::Store(error.into())
    }
}
