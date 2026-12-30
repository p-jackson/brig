use brig_domain::{Priority, RiskLevel, Stage, TaskId, TaskKind, TaskState};

use crate::{Attachment, StuckReason};

/// A Task without its description.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaskSummary {
    /// The id.
    pub id: TaskId,
    /// The name of the Project it belongs to.
    pub project: String,
    /// What it is expected to produce.
    pub kind: TaskKind,
    /// The title.
    pub title: String,
    /// The Ticket identifier, when it has one.
    pub ticket: Option<String>,
    /// Whether it is only part of its Ticket.
    pub is_part_of_ticket: bool,
    /// The least Risk Level any of its Changes may have, when it has one.
    pub minimum_risk: Option<RiskLevel>,
    /// How soon it is handed out.
    pub priority: Priority,
    /// The Tasks it depends on, oldest first.
    pub depends_on: Vec<TaskId>,
    /// Where it stands.
    pub state: TaskState,
    /// The hold a Worker has on it, when one has.
    pub claim: Option<Claim>,
    /// The Tasks it depends on that were cancelled, oldest first. While there are any it stays
    /// blocked.
    pub cancelled_dependencies: Vec<TaskId>,
}

/// A Worker's hold on a Task.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Claim {
    /// The Worker's name.
    pub worker: String,
    /// The Stage the Task is in.
    pub stage: Stage,
    /// Whether the Worker is silent: the Coordinator has not heard from it for the time the
    /// configuration sets.
    pub is_worker_silent: bool,
    /// Whether the Worker said that it is stuck and has not carried on since.
    pub is_stuck: bool,
}

/// A Task in full.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Task {
    /// Everything but the description.
    pub summary: TaskSummary,
    /// The description, when it has one.
    pub description: Option<String>,
    /// The Tasks it depends on, oldest first.
    pub dependencies: Vec<Dependency>,
    /// Its Attachments, oldest first. Empty for a Worker that may not read them.
    pub attachments: Vec<Attachment>,
    /// Why it was cancelled, when it was and a reason was given.
    pub cancel_reason: Option<String>,
    /// Every reason a Worker gave for being stuck on it, oldest first.
    pub stuck_reasons: Vec<StuckReason>,
}

/// A Task that another depends on, with what it produced.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Dependency {
    /// The Task.
    pub task: TaskSummary,
    /// The report it was completed with, when it was.
    pub report: Option<Attachment>,
}
