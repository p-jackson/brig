use std::collections::BTreeSet;
use std::io;

use brig_domain::{
    AttachmentId, AttachmentLabel, MOST_WATCHED_PATHS, Malformed, Priority, ProjectName,
    RepositoryName, RiskLevel, TaskFields, TaskId, TaskKey, TaskState, WorkerName,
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
    /// A Task was edited.
    TaskEdited(Box<EditedTask>),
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
    /// A Follow-up was marked as dealt with.
    FollowUpMarked {
        /// The id of the Attachment it is.
        follow_up_id: i64,
        /// The Task it is on.
        task_id: i64,
        /// The Task that came of it, when one did.
        became_task_id: Option<i64>,
    },
    /// The mark on a Follow-up was taken away.
    FollowUpUnmarked {
        /// The id of the Attachment it is.
        follow_up_id: i64,
        /// The Task it is on.
        task_id: i64,
    },
    /// Guidance was added to a Task.
    GuidanceAdded {
        /// The id of the Task.
        task_id: i64,
        /// The id of the Attachment that holds it.
        attachment_id: i64,
    },
    /// A Repository got a Watched Path of its own.
    WatchedPathAdded {
        /// The name of the Repository.
        repository: String,
        /// The pattern.
        pattern: String,
        /// The label it was given.
        label: String,
    },
    /// A Repository lost a Watched Path of its own.
    WatchedPathRemoved {
        /// The name of the Repository.
        repository: String,
        /// The pattern.
        pattern: String,
        /// The label it had.
        label: String,
    },
    /// A default Watched Path was switched off for a Repository.
    DefaultWatchedPathSwitchedOff {
        /// The name of the Repository.
        repository: String,
        /// The pattern.
        pattern: String,
    },
    /// A default Watched Path was switched on again for a Repository.
    DefaultWatchedPathSwitchedOn {
        /// The name of the Repository.
        repository: String,
        /// The pattern.
        pattern: String,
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
        /// The id of the Task it held, when it held one.
        task_id: Option<i64>,
    },
}

/// What an edit of a Task did. A field that did not change is None.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct EditedTask {
    /// Its id.
    pub task_id: i64,
    /// The title.
    pub title: Option<Edited<String>>,
    /// The description.
    pub description: Option<Edited<Option<String>>>,
    /// The Ticket identifier.
    pub ticket: Option<Edited<Option<String>>>,
    /// Whether it is only part of its Ticket.
    pub is_part_of_ticket: Option<Edited<bool>>,
    /// The least Risk Level any of its Changes may have.
    pub minimum_risk: Option<Edited<Option<RiskLevel>>>,
    /// How soon it is handed out.
    pub priority: Option<Edited<Priority>>,
    /// The Tasks it depends on, oldest first.
    pub depends_on: Option<Edited<Vec<i64>>>,
}

/// A field before an edit and after it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Edited<T> {
    /// What it was.
    pub before: T,
    /// What it became.
    pub after: T,
}

impl<T: PartialEq> Edited<T> {
    fn between(before: T, after: T) -> Option<Self> {
        (before != after).then_some(Self { before, after })
    }
}

impl EditedTask {
    pub(crate) fn between(task: TaskId, before: TaskFields, after: TaskFields) -> Self {
        let ids = |tasks: BTreeSet<TaskId>| tasks.into_iter().map(|id| id.0).collect();
        Self {
            task_id: task.0,
            title: Edited::between(before.title, after.title),
            description: Edited::between(before.description, after.description),
            ticket: Edited::between(before.ticket, after.ticket),
            is_part_of_ticket: Edited::between(before.is_part_of_ticket, after.is_part_of_ticket),
            minimum_risk: Edited::between(before.minimum_risk, after.minimum_risk),
            priority: Edited::between(before.priority, after.priority),
            depends_on: Edited::between(ids(before.depends_on), ids(after.depends_on)),
        }
    }
}

impl Change {
    pub(crate) fn task_id(&self) -> Option<i64> {
        match self {
            Self::ProjectCreated { .. }
            | Self::ProjectRenamed { .. }
            | Self::RepositoryAdded { .. }
            | Self::WatchedPathAdded { .. }
            | Self::WatchedPathRemoved { .. }
            | Self::DefaultWatchedPathSwitchedOff { .. }
            | Self::DefaultWatchedPathSwitchedOn { .. }
            | Self::WorkerRegistered { .. }
            | Self::WorkerConfirmed { .. } => None,
            Self::WorkerRemoved { task_id, .. } => *task_id,
            Self::TaskEdited(edited) => Some(edited.task_id),
            Self::TaskAdded { task_id, .. }
            | Self::TaskCancelled { task_id, .. }
            | Self::TaskReleased { task_id, .. }
            | Self::FollowUpMarked { task_id, .. }
            | Self::FollowUpUnmarked { task_id, .. }
            | Self::GuidanceAdded { task_id, .. } => Some(*task_id),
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
    /// No removed Worker has this id.
    #[error("there is no removed Worker with the id {0}")]
    RemovedWorker(i64),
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
    /// A new pull-request Task named a Repository that takes report Tasks only.
    #[error(
        "the `origin` of the Repository `{0}` is not on github.com, so it takes report Tasks only"
    )]
    RepositoryNotOnGitHub(RepositoryName),
    /// The Repository has a Watched Path of its own with this pattern already.
    #[error("the Repository `{repository}` already has the Watched Path `{pattern}`")]
    WatchedPathTaken {
        /// The Repository.
        repository: RepositoryName,
        /// The pattern.
        pattern: String,
    },
    /// The Repository has no Watched Path of its own with this pattern.
    #[error("the Repository `{repository}` has no Watched Path `{pattern}` of its own")]
    NoWatchedPath {
        /// The Repository.
        repository: RepositoryName,
        /// The pattern.
        pattern: String,
    },
    /// The Repository has as many Watched Paths of its own as it may.
    #[error(
        "the Repository `{0}` has {MOST_WATCHED_PATHS} Watched Paths of its own, which is the most"
    )]
    TooManyWatchedPaths(RepositoryName),
    /// A Task was to depend on one of another Project.
    #[error(
        "Task {dependency} is not in the Project `{project}`, so no Task there can depend on it"
    )]
    DependencyInAnotherProject {
        /// The Task it was to depend on.
        dependency: TaskId,
        /// The Project of the Task that was to depend on it.
        project: String,
    },
    /// A Task was to depend on one that depends on it, or on itself.
    #[error("Task {task} cannot depend on Task {dependency}: that makes a cycle")]
    DependencyCycle {
        /// The Task.
        task: TaskId,
        /// The Task it was to depend on.
        dependency: TaskId,
    },
    /// A Task was no longer to depend on one it does not depend on.
    #[error("Task {task} does not depend on Task {dependency}")]
    NotADependency {
        /// The Task.
        task: TaskId,
        /// The Task it does not depend on.
        dependency: TaskId,
    },
    /// The fields of a Task cannot be what an edit makes of them.
    #[error(transparent)]
    Malformed(#[from] Malformed),
    /// A Task that a Worker holds was to be edited.
    #[error("Task {0} is claimed, and a claimed Task cannot be edited: release it first")]
    TaskClaimed(TaskId),
    /// A Task that has ended was to be cancelled, edited or given guidance.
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
    /// An Attachment of another kind was named as a Follow-up.
    #[error("Attachment {id} is a {} and not a Follow-up", label.as_str())]
    NotAFollowUp {
        /// The Attachment.
        id: AttachmentId,
        /// What it is.
        label: AttachmentLabel,
    },
    /// A new Task was to come from a Follow-up that is dealt with.
    #[error("Follow-up {0} is dealt with already: undo that to add a Task from it")]
    FollowUpDealtWith(AttachmentId),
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
    /// The Worker to remove holds a Task, and its removal was not forced.
    #[error(
        "the Worker `{worker}` holds Task {task}, and work in its clone that is not pushed is lost \
         with it: `--force` removes it all the same"
    )]
    WorkerHoldsTask {
        /// The Worker.
        worker: WorkerName,
        /// The Task.
        task: TaskId,
    },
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
