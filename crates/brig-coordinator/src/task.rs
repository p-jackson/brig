use brig_domain::{Priority, RiskLevel, TaskId, TaskKind, TaskState};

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
}

/// A Task in full.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Task {
    /// Everything but the description.
    pub summary: TaskSummary,
    /// The description, when it has one.
    pub description: Option<String>,
    /// The Tasks it depends on, oldest first.
    pub dependencies: Vec<TaskSummary>,
}
