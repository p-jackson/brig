use brig_coordinator::{Claim, TaskSummary};
use brig_domain::{Stage, TaskId, TaskState};

#[derive(PartialEq)]
pub struct Standing {
    pub tone: &'static str,
    pub words: &'static str,
    pub detail: String,
}

impl Standing {
    pub fn of(task: &TaskSummary, is_complete: impl Fn(TaskId) -> bool) -> Self {
        let (tone, words, detail) = match (task.state, &task.claim) {
            (TaskState::WaitingForReview, claim) => {
                let detail = claim.as_ref().map_or(String::new(), Self::of_a_review);
                ("you", "Waiting for you", detail)
            }
            (TaskState::Claimed, Some(claim)) if claim.is_stuck => {
                let silent = silent_mark(claim);
                let detail = format!("stuck, has a question{silent}");
                ("you", "Waiting for you", detail)
            }
            (TaskState::Claimed, claim) => {
                let detail = claim.as_ref().map_or(String::new(), progress_in_words);
                ("going", "In progress", detail)
            }
            (TaskState::Ready, _) => {
                let detail = match &task.repository {
                    Some(repository) => format!("for any {repository} Worker"),
                    None => "for any Worker".into(),
                };
                ("ready", "Ready", detail)
            }
            (TaskState::Blocked, _) => ("blocked", "Blocked", blocked_by(task, is_complete)),
            (TaskState::Complete, _) => ("complete", "Complete", String::new()),
            (TaskState::Cancelled, _) if task.is_rejected => ("ended", "Rejected", String::new()),
            (TaskState::Cancelled, _) => ("ended", "Cancelled", String::new()),
        };
        Self {
            tone,
            words,
            detail,
        }
    }

    fn of_a_review(claim: &Claim) -> String {
        let stuck = if claim.is_stuck {
            " and stuck, has a question"
        } else {
            ""
        };
        format!("review first{stuck}{}", silent_mark(claim))
    }

    pub fn in_full(&self) -> String {
        if self.detail.is_empty() {
            self.words.into()
        } else {
            format!("{}: {}", self.words, self.detail)
        }
    }
}

fn progress_in_words(claim: &Claim) -> String {
    let progress = &claim.progress;
    let round = progress.round.map(|round| format!("round {round}"));
    [
        progress.stage.map(|stage| stage_in_words(stage).to_owned()),
        round,
        progress.is_sent_back.then(|| "sent back".to_owned()),
        claim
            .approved
            .is_some()
            .then(|| "approved, not yet opened".to_owned()),
        claim.is_worker_silent.then(|| "Worker silent".to_owned()),
    ]
    .into_iter()
    .flatten()
    .collect::<Vec<_>>()
    .join(", ")
}

const fn silent_mark(claim: &Claim) -> &'static str {
    if claim.is_worker_silent {
        ", Worker silent"
    } else {
        ""
    }
}

pub const fn stage_in_words(stage: Stage) -> &'static str {
    match stage {
        Stage::Plan => "Plan",
        Stage::Investigate => "Investigate",
        Stage::Implement => "Implement",
        Stage::Checks => "Checks",
        Stage::SelfReview => "Self-review",
        Stage::Verdict => "Verdict",
        Stage::Open => "Opening",
    }
}

fn blocked_by(task: &TaskSummary, is_complete: impl Fn(TaskId) -> bool) -> String {
    let cancelled = &task.cancelled_dependencies;
    let is_waited_for = |id: &TaskId| !is_complete(*id) && !cancelled.contains(id);
    let waited_for = task.depends_on.iter().copied().filter(is_waited_for);
    let waited_for: Vec<_> = waited_for.collect();
    let mut parts = Vec::new();
    if !waited_for.is_empty() {
        parts.push(format!("after {}", numbered(&waited_for)));
    }
    if !cancelled.is_empty() {
        parts.push(format!("by cancelled {}", numbered(cancelled)));
    }
    parts.join(", ")
}

pub fn is_held_up_by(task: &TaskSummary, other: TaskId) -> bool {
    task.state == TaskState::Blocked && task.depends_on.contains(&other)
}

pub fn numbered(tasks: &[TaskId]) -> String {
    let tasks: Vec<_> = tasks.iter().map(|task| format!("#{task}")).collect();
    tasks.join(", ")
}

#[cfg(test)]
pub mod tests {
    use std::collections::{BTreeMap, BTreeSet};

    use brig_domain::{ClaimId, HeldUp, Priority, Progress, TaskKind};

    use super::*;

    pub fn claim(stage: Option<Stage>, round: Option<u32>) -> Claim {
        Claim {
            id: ClaimId(5),
            worker: "ada".into(),
            progress: Progress {
                stage,
                change: Some("api".to_owned().try_into().unwrap()),
                round,
                accepted_next: Vec::new(),
                is_sent_back: false,
            },
            marks: BTreeMap::new(),
            causes: BTreeSet::new(),
            is_worker_silent: false,
            is_stuck: false,
            held_up: HeldUp::default(),
            sent_back: None,
            approved: None,
            was_approval_dropped: false,
        }
    }

    pub fn task(state: TaskState, claim: Option<Claim>) -> TaskSummary {
        TaskSummary {
            id: TaskId(9),
            project: "web".into(),
            kind: TaskKind::Report,
            repository: Some("shop".into()),
            title: String::new(),
            ticket: None,
            is_part_of_ticket: false,
            minimum_risk: None,
            priority: Priority::Normal,
            depends_on: [1, 2, 3].map(TaskId).into(),
            state,
            is_rejected: false,
            ended_at: None,
            claim,
            cancelled_dependencies: Vec::new(),
            pull_requests: Vec::new(),
        }
    }

    fn in_full(task: &TaskSummary) -> String {
        Standing::of(task, |id| id == TaskId(1)).in_full()
    }

    #[test]
    fn a_held_task_says_how_far_it_is_and_never_what_its_worker_wrote() {
        let mut held = claim(Some(Stage::SelfReview), Some(2));
        let in_words = |claim: &Claim| in_full(&task(TaskState::Claimed, Some(claim.clone())));
        assert_eq!(in_words(&held), "In progress: Self-review, round 2");
        held.progress.is_sent_back = true;
        held.is_worker_silent = true;
        assert_eq!(
            in_words(&held),
            "In progress: Self-review, round 2, sent back, Worker silent"
        );
        held.is_stuck = true;
        assert_eq!(
            in_words(&held),
            "Waiting for you: stuck, has a question, Worker silent"
        );
        let opening = claim(Some(Stage::Open), None);
        assert_eq!(in_words(&opening), "In progress: Opening");
        let waiting = task(TaskState::WaitingForReview, Some(claim(None, None)));
        assert_eq!(in_full(&waiting), "Waiting for you: review first");
        let mut both = claim(None, None);
        both.is_stuck = true;
        let both = task(TaskState::WaitingForReview, Some(both));
        assert_eq!(
            in_full(&both),
            "Waiting for you: review first and stuck, has a question"
        );
    }

    #[test]
    fn a_task_nobody_holds_says_what_it_needs() {
        let mut waits = task(TaskState::Blocked, None);
        assert_eq!(in_full(&waits), "Blocked: after #2, #3");
        waits.cancelled_dependencies = vec![TaskId(3)];
        assert_eq!(in_full(&waits), "Blocked: after #2, by cancelled #3");
        waits.cancelled_dependencies = vec![TaskId(2), TaskId(3)];
        assert_eq!(in_full(&waits), "Blocked: by cancelled #2, #3");

        let mut ready = task(TaskState::Ready, None);
        assert_eq!(in_full(&ready), "Ready: for any shop Worker");
        ready.repository = None;
        assert_eq!(in_full(&ready), "Ready: for any Worker");
    }

    #[test]
    fn an_ended_task_says_how_it_ended() {
        assert_eq!(in_full(&task(TaskState::Complete, None)), "Complete");
        let mut cancelled = task(TaskState::Cancelled, None);
        assert_eq!(in_full(&cancelled), "Cancelled");
        cancelled.is_rejected = true;
        assert_eq!(in_full(&cancelled), "Rejected");
    }
}
