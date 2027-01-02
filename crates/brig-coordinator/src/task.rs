use std::collections::{BTreeMap, BTreeSet};

use brig_domain::{
    Cause, ChangeProgress, ChangeValues, ChecksResult, ClaimId, Examination, HeldUp, MatchedPath,
    Outcome, Priority, Progress, ReviewResult, Reviewer, RiskLevel, Stage, TaskId, TaskKind,
    TaskState,
};
use jiff::Timestamp;

use crate::overview::waits_for_operator;
use crate::{Approved, Attachment, ClaimEnd, SentBack, StuckReason, Verdict};

/// What came of adding Tasks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AddedTasks {
    /// The id each Task got, in the order they were given.
    pub ids: Vec<TaskId>,
    /// What they depend on that their Workers may not be able to build on.
    pub not_in_line: Vec<DependenciesNotInLine>,
}

/// Pull-request Tasks of one Repository that a new Task depends on, and that are not in one line.
/// While two of them are unmerged there is no one branch to start from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DependenciesNotInLine {
    /// The new Task.
    pub task: TaskId,
    /// The name of the Repository.
    pub repository: String,
    /// Its dependencies there of which each has another that it does not depend on and that does
    /// not depend on it, oldest first.
    pub dependencies: Vec<TaskId>,
}

/// A Task without its description.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaskSummary {
    /// The id.
    pub id: TaskId,
    /// The name of the Project it belongs to.
    pub project: String,
    /// What it is expected to produce.
    pub kind: TaskKind,
    /// The name of the Repository it must be worked in, which a pull-request Task always has.
    pub repository: Option<String>,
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
    /// Whether it is cancelled because the Operator rejected its Changes.
    pub is_rejected: bool,
    /// When it was completed or cancelled, when it was.
    pub ended_at: Option<Timestamp>,
    /// The hold a Worker has on it, when one has.
    pub claim: Option<Claim>,
    /// The Tasks it depends on that were cancelled, oldest first. While there are any it stays
    /// blocked.
    pub cancelled_dependencies: Vec<TaskId>,
    /// The pull requests it was completed with, those of the lowest Change first. Empty while it is
    /// not complete, and for a report Task.
    pub pull_requests: Vec<OpenedPullRequest>,
}

impl TaskSummary {
    /// Whether it waits for the Operator: for their review, or because its Worker is stuck. A
    /// Worker that is only silent asks nothing of them.
    #[must_use]
    pub fn waits_for_operator(&self) -> bool {
        let is_stuck = self.claim.as_ref().is_some_and(|claim| claim.is_stuck);
        waits_for_operator(self.state, is_stuck)
    }
}

/// A pull request that a Task was completed with. GitHub was never asked about it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenedPullRequest {
    /// The name of the Worker that opened it.
    pub worker: String,
    /// The key of the Change it is for.
    pub change: String,
    /// Its address, which is in the Task's Repository on `github.com`.
    pub url: String,
    /// The name of the branch it was opened from.
    pub branch: String,
    /// The commit that branch ended at.
    pub head: String,
}

/// A Worker's hold on a Task.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Claim {
    /// Its number.
    pub id: ClaimId,
    /// The Worker's name.
    pub worker: String,
    /// Where it stands: its Stage and what the Coordinator accepts next.
    pub progress: Progress,
    /// What the checks and the reviews came to, as far as they still count.
    pub marks: BTreeMap<Examination, Outcome>,
    /// The causes for the Operator's review that its Verdict was accepted with, on whichever
    /// Change. Empty while it does not wait for that review.
    pub causes: BTreeSet<Cause>,
    /// Whether the Worker is silent: the Coordinator has not heard from it for the time the
    /// configuration sets.
    pub is_worker_silent: bool,
    /// Whether the Worker said that it is stuck and has not carried on since.
    pub is_stuck: bool,
    /// Which time of being stuck and which silence those are.
    pub held_up: HeldUp,
    /// The last time the Operator sent the Task back under it, when that ever was.
    pub sent_back: Option<SentBack>,
    /// What the Operator approved. None unless its last Move is a Verdict that was
    /// approved.
    pub approved: Option<Approved>,
    /// Whether a Move under it dropped an approval. From then on only a Verdict that asks for the
    /// Operator's review is accepted.
    pub was_approval_dropped: bool,
}

/// A Claim as it is kept, also after it ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PastClaim {
    /// The name of the Worker it belongs to.
    pub worker: String,
    /// How the host side ended it, when it did. None while it is held, and when the Worker
    /// completed the Task.
    pub lost_as: Option<ClaimEnd>,
    /// Whether the Worker has checked in since the silence that was asked about. False when none
    /// was.
    pub has_checked_in: bool,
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
    /// The Changes of the plan accepted under its latest Claim, the lowest first. Empty when that
    /// Claim was released.
    pub changes: Vec<TaskChange>,
    /// The Changes that a later plan under that Claim dropped and that still give a cause for the
    /// Operator's review, the first dropped first.
    pub dropped_changes: Vec<DroppedTaskChange>,
    /// The last Verdict accepted under that Claim, when there is one.
    pub verdict: Option<Verdict>,
    /// The report it was completed with. None while it is not complete, for a pull-request Task,
    /// and for a Worker that may not read it.
    pub report: Option<Report>,
}

impl Task {
    /// The highest Risk Level of its Changes. None when it has no Changes.
    #[must_use]
    pub fn risk_level(&self) -> Option<RiskLevel> {
        let levels = self.changes.iter().map(|change| change.values.risk_level);
        levels.max()
    }
}

/// A part of a Task's work that becomes one pull request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaskChange {
    /// The name of the Worker that declared it.
    pub worker: String,
    /// What it is named by within the Task.
    pub key: String,
    /// What was declared about it.
    pub values: ChangeValues,
    /// What its last accepted implement Move said. None before the first.
    pub implemented: Option<ImplementedChange>,
    /// The Stage it is at by itself. None once it is through.
    pub stage: Option<Stage>,
    /// What its last checks Move said. None before the first.
    pub checks: Option<LatestChecks>,
    /// What each reviewer said of it last.
    pub reviews: Vec<LatestReview>,
    /// The reviewers a Self-review of it needs.
    pub required_reviews: Vec<Reviewer>,
    /// What its checks and its reviews came to, by the same rule as the marks of its Claim.
    pub outcomes: BTreeMap<Examination, Outcome>,
}

impl TaskChange {
    pub(crate) fn new(
        worker: String,
        progress: ChangeProgress,
        watched_paths: Vec<MatchedPath>,
        size: Option<ChangeSize>,
    ) -> Self {
        let checks = progress.checks.as_ref().map(|checks| LatestChecks {
            result: checks.result,
            round: checks.round,
            is_current: progress.are_checks_current(),
        });
        let reviews = progress.reviews.iter();
        let reviews = reviews.map(|(&reviewer, review)| LatestReview {
            reviewer,
            result: review.result,
            round: review.round,
            is_current: progress.is_current(review),
        });
        Self {
            worker,
            checks,
            reviews: reviews.collect(),
            required_reviews: progress.required_reviews(),
            outcomes: progress.outcomes(),
            stage: progress.stage(),
            key: progress.key.to_string(),
            values: progress.values,
            implemented: progress.commits.map(|commits| ImplementedChange {
                base: commits.base.to_string(),
                head: commits.head.to_string(),
                size,
                is_due_again: commits.is_due_again,
                is_base_unchecked: commits.is_base_unchecked && commits.was_base_looked_for,
                watched_paths,
            }),
        }
    }
}

/// A Change that a later plan left out and that still gives a cause for the Operator's review.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DroppedTaskChange {
    /// The name of the Worker that declared it.
    pub worker: String,
    /// The key it had.
    pub key: String,
    /// What was declared about it.
    pub values: ChangeValues,
    /// The first of the Watched Paths that matched a file of it in any implement Move.
    pub watched_paths: Vec<MatchedPath>,
    /// How many matched in all.
    pub all_watched_paths: usize,
}

/// What the last checks Move on a Change said.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LatestChecks {
    /// The result.
    pub result: ChecksResult,
    /// The number of the round.
    pub round: u32,
    /// Whether it is about the head the Change has now.
    pub is_current: bool,
}

/// What a reviewer said last of a Change.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LatestReview {
    /// The reviewer.
    pub reviewer: Reviewer,
    /// The result.
    pub result: ReviewResult,
    /// The number of the round it came in.
    pub round: u32,
    /// Whether it still counts for the Change as it is now.
    pub is_current: bool,
}

/// Where a Change stands since its last accepted implement Move.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImplementedChange {
    /// The commit its own diff starts from.
    pub base: String,
    /// The commit it ends at.
    pub head: String,
    /// How large its own diff is. None when it was built before sizes were kept.
    pub size: Option<ChangeSize>,
    /// Whether it needs another implement Move, because its base is not the head that the Change
    /// below it has now, or because it is the lowest now and another was built as the lowest last.
    pub is_due_again: bool,
    /// Whether it is the lowest and the Coordinator looked for its base and found it neither on the
    /// default branch of `origin` nor at the head of a pull request of a dependency.
    pub is_base_unchecked: bool,
    /// The Watched Paths that matched a file of its own diff in any implement Move on it.
    pub watched_paths: Vec<MatchedPath>,
}

/// How large the diff of a Change is, as git counts it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ChangeSize {
    /// How many files it changes.
    pub files: u64,
    /// How many of those files have no lines counted, because git takes them for something other
    /// than text or finds them too large.
    pub files_not_counted: u64,
    /// How many lines it adds in the other files.
    pub lines_added: u64,
    /// How many lines it removes in the other files.
    pub lines_removed: u64,
}

/// A Task that another depends on, with what it produced.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Dependency {
    /// The Task.
    pub task: TaskSummary,
    /// The report it was completed with, when it was.
    pub report: Option<Report>,
}

/// A report that a Task was completed with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Report {
    /// The document.
    pub attachment: Attachment,
    /// The commit handed in with it, which is a Leftover until it is deleted.
    pub commit: Option<String>,
    /// The name of the prototype branch that the Worker pushed with it.
    pub branch: Option<String>,
}
