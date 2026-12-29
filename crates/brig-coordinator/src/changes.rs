use std::io;

use brig_domain::{
    AttachmentId, ProjectName, RepositoryName, TaskId, TaskKey, TaskState, WorkerName,
};
use jiff::Timestamp;
use serde::{Deserialize, Serialize};

use crate::{CheckoutError, StoreError};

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
    /// A Task was added.
    TaskAdded {
        /// The id it got.
        task_id: i64,
        /// The name of its Project.
        project: String,
        /// The title it was given.
        title: String,
    },
    /// A Repository was registered.
    RepositoryAdded {
        /// The name it was given.
        name: String,
        /// The path of its checkout.
        path: String,
    },
    /// A Task was cancelled.
    TaskCancelled {
        /// Its id.
        task_id: i64,
        /// The name of the Worker that held it, when one did.
        worker: Option<String>,
        /// Why, when a reason was given.
        reason: Option<String>,
    },
    /// A Task was released.
    TaskReleased {
        /// Its id.
        task_id: i64,
        /// The name of the Worker that held it.
        worker: String,
        /// Why, when a reason was given.
        reason: Option<String>,
    },
    /// A Worker was registered, and was pending from then on.
    WorkerRegistered {
        /// The name it got.
        name: String,
    },
    /// A Worker was made live.
    WorkerConfirmed {
        /// Its name.
        name: String,
    },
    /// A Worker was removed.
    WorkerRemoved {
        /// The name it had.
        name: String,
    },
}

impl Change {
    pub(crate) fn task_id(&self) -> Option<i64> {
        match self {
            Self::ProjectCreated { .. }
            | Self::ProjectRenamed { .. }
            | Self::RepositoryAdded { .. }
            | Self::WorkerRegistered { .. }
            | Self::WorkerConfirmed { .. }
            | Self::WorkerRemoved { .. } => None,
            Self::TaskAdded { task_id, .. }
            | Self::TaskCancelled { task_id, .. }
            | Self::TaskReleased { task_id, .. } => Some(*task_id),
        }
    }
}

/// Something the host side named that does not exist.
#[derive(Debug, thiserror::Error)]
pub enum Unknown {
    /// No Project has this name.
    #[error("there is no Project named `{0}`")]
    Project(ProjectName),
    /// No Repository has this name.
    #[error("there is no Repository named `{0}`")]
    Repository(RepositoryName),
    /// No Task has this id.
    #[error("there is no Task {0}")]
    Task(TaskId),
    /// No Attachment has this id.
    #[error("there is no Attachment {0}")]
    Attachment(AttachmentId),
    /// No Worker has this name.
    #[error("there is no Worker named `{0}`")]
    Worker(WorkerName),
}

/// Why the host side could not read what it asked for.
#[derive(Debug, thiserror::Error)]
pub enum ReadError {
    /// It named something that does not exist.
    #[error(transparent)]
    Unknown(#[from] Unknown),
    /// The database failed.
    #[error(transparent)]
    Store(#[from] StoreError),
}

impl From<sqlx::Error> for ReadError {
    fn from(error: sqlx::Error) -> Self {
        Self::Store(StoreError::Read(error))
    }
}

/// Why a host-side change was not made. Nothing is recorded then.
#[derive(Debug, thiserror::Error)]
pub enum ChangeError {
    /// It named something that does not exist.
    #[error(transparent)]
    Unknown(#[from] Unknown),
    /// A Project has this name already.
    #[error("there is already a Project named `{0}`")]
    ProjectNameTaken(ProjectName),
    /// A Repository has this name already.
    #[error("there is already a Repository named `{0}`")]
    RepositoryNameTaken(RepositoryName),
    /// No Sandbox may be made from the checkout.
    #[error(transparent)]
    Checkout(#[from] CheckoutError),
    /// The setup script is not there.
    #[error("could not find the setup script {script}: {reason}")]
    NoSetupScript {
        /// The script.
        script: String,
        /// What the attempt ended in.
        reason: io::Error,
    },
    /// The setup script is where a Worker could read it.
    #[error("the setup script {script} is inside the checkout {checkout}: keep it outside")]
    SetupScriptInCheckout {
        /// The script.
        script: String,
        /// The checkout, of any Repository.
        checkout: String,
    },
    /// The checkout has another Repository's setup script in it.
    #[error("the setup script {script} of the Repository `{repository}` is inside the checkout")]
    CheckoutHoldsSetupScript {
        /// The Repository that has the script.
        repository: String,
        /// The script.
        script: String,
    },
    /// A new Task named a Repository, which no Task can yet.
    #[error("the Repository `{0}` is registered, and no Task can name one yet")]
    RepositoryNotTaken(RepositoryName),
    /// A new Task was to depend on a Task of another Project.
    #[error(
        "Task {dependency} is not in the Project `{project}`, so no Task there can depend on it"
    )]
    DependencyInAnotherProject {
        /// The Task it was to depend on.
        dependency: TaskId,
        /// The Project of the new Task.
        project: ProjectName,
    },
    /// A Task that has ended was to be cancelled.
    #[error("Task {task} is {} already, and that is final", state.as_str())]
    TaskEnded {
        /// The Task.
        task: TaskId,
        /// How it ended.
        state: TaskState,
    },
    /// A Task that no Worker holds was to be released.
    #[error("Task {task} is {}, and only a claimed Task can be released", state.as_str())]
    TaskNotClaimed {
        /// The Task.
        task: TaskId,
        /// Where it stands.
        state: TaskState,
    },
    /// One of the Tasks of a call was refused.
    #[error("Task `{key}`: {reason}")]
    InTask {
        /// What the call named it by.
        key: TaskKey,
        /// Why it was refused.
        reason: Box<ChangeError>,
    },
    /// A Worker has this name already.
    #[error("there is already a Worker named `{0}`")]
    WorkerNameTaken(WorkerName),
    /// The Worker to remove is live.
    #[error("the Worker `{0}` is live, and only one that is still pending can be removed")]
    WorkerIsLive(WorkerName),
    /// The database failed.
    #[error(transparent)]
    Store(#[from] StoreError),
}

impl ChangeError {
    pub(crate) fn in_task(self, key: Option<&TaskKey>) -> Self {
        match (self, key) {
            (Self::Store(error), _) => Self::Store(error),
            (reason, None) => reason,
            (reason, Some(key)) => Self::InTask {
                key: key.clone(),
                reason: reason.into(),
            },
        }
    }
}

impl From<sqlx::Error> for ChangeError {
    fn from(error: sqlx::Error) -> Self {
        Self::Store(error.into())
    }
}
