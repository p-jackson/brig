//! The Coordinator: its store, its services, its listeners and its configuration.

mod alerts;
mod attachments;
mod board_listener;
mod board_sessions;
mod call_rate;
mod changes;
#[cfg(test)]
mod checked_bases;
mod checkout;
mod claims;
mod clock;
mod command_line;
mod commands;
mod config;
mod connection;
mod coordinator;
mod decisions;
mod declarations;
mod feed;
#[cfg(test)]
mod fetched_origin;
mod follow_ups;
mod gate;
mod git;
mod host_service;
mod implementing;
mod moves;
#[cfg(test)]
mod opening;
mod overview;
mod packs;
mod panes;
mod paths;
mod project;
#[cfg(test)]
mod random_calls;
mod refusals;
#[cfg(test)]
mod releasing;
mod reports;
mod repositories;
#[cfg(test)]
mod review_alerts;
mod review_worktree;
mod reviews;
#[cfg(test)]
mod revising;
mod run;
mod server;
mod silence;
mod socket;
mod status;
mod store;
mod task;
mod tidy_up;
mod usage;
mod usage_updates;
mod verdicts;
mod waiting;
mod worker_port;
mod worker_service;
mod workers;

pub use alerts::{AlertCommandStanding, TestAlertError};
pub use attachments::{Attachment, HandedIn, HandedInResult};
pub use board_listener::BoardListener;
pub use board_sessions::{BOARD_SIGN_IN_PATH, OpenBoardError, RedeemBoardLinkError};
pub use changes::{
    Change, ChangeError, Door, Edited, EditedRepository, EditedTask, HostSideChange, ReadError,
    SetupScriptError, Unknown,
};
pub use checkout::{CheckoutError, Dirt, git_in};
pub use claims::{ClaimEnd, LostTask, NextTask, WorkerCallError};
pub use clock::{Clock, ClockHands};
pub use command_line::{CommandError, CommandLine};
pub use config::{BoardPort, Config, ConfigError, WorkerPorts};
pub use coordinator::Coordinator;
pub use decisions::{Approved, Decided, SentBack};
pub use feed::{Update, Updates};
pub use follow_ups::FollowUp;
pub use git::{FetchOriginError, OF_ORIGIN, fetch_origin_for};
pub use overview::{Overview, WaitingTask};
pub use panes::{HoldPaneError, PaneStanding};
pub use paths::{Paths, PathsError};
pub use project::Project;
pub use refusals::{RefusalRow, ShownRefusals};
pub use repositories::{CheckRepositoryError, Repository};
pub use review_worktree::Edit;
pub use reviews::{
    DeleteLeftoverError, DeletedLeftover, Leftover, OpenReviewError, RemainingRef, Review,
    ReviewedChange,
};
pub use run::{RunError, run, with_coordinator};
pub use server::Stop;
pub use socket::SocketError;
pub use status::{COMMIT, Status, VERSION, VERSION_AND_COMMIT};
pub use store::StoreError;
pub use task::{
    AddedTasks, ChangeSize, Claim, DependenciesNotInLine, Dependency, DroppedTaskChange,
    ImplementedChange, LatestChecks, LatestReview, OpenedPullRequest, PastClaim, Report, Task,
    TaskChange, TaskSummary,
};
pub use usage::{DroppedUsage, RecordedUsage, TaskUsage, UsageUnderClaim};
pub use usage_updates::{LastTaskUsage, TaskUsageUpdates};
pub use verdicts::Verdict;
pub use waiting::{StuckEnd, StuckReason};
pub use workers::{RegisterWorkerError, Registration, RemovedWorker, Worker, WorkerStanding};
