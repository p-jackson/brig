use brig_domain::{
    AttachmentId, CausesOfChange, ChangeInVerdict, ChangeKey, CoveredCommits, Recommendation,
    VerdictId,
};

use jiff::Timestamp;

use crate::Coordinator;

/// What a Worker recommended to do with the Changes of a Task.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Verdict {
    /// Its number, which a Decision names it by.
    pub id: VerdictId,
    /// The name of the Worker.
    pub worker: String,
    /// What it recommended.
    pub recommendation: Recommendation,
    /// What it says of each Change, the lowest first.
    pub changes: Vec<(ChangeKey, ChangeInVerdict)>,
    /// Every cause for the Operator's review there was when it was accepted: those of the Task as a
    /// whole, and then the lowest Change first.
    pub causes: Vec<CausesOfChange>,
    /// The Attachment with its reasons.
    pub reasons: AttachmentId,
    /// The Attachment with the feedback it was sent back with, when it was.
    pub feedback: Option<AttachmentId>,
    /// Whether a Session of the Worker was listening when it was answered. None when it has no
    /// answer, or one from before this was kept.
    pub was_listening: Option<bool>,
    /// When a later Move of the Worker dropped the Operator's approval of it. None when it was not
    /// approved, or no Move dropped the approval.
    pub approval_dropped_at: Option<Timestamp>,
}

impl Verdict {
    /// The commits it covers, the lowest Change first, which approving it approves. Gives the
    /// lowest Change that has none when there is one, and then it cannot be approved.
    pub fn commits(&self) -> Result<CoveredCommits, &ChangeKey> {
        CoveredCommits::of(self.changes.iter().map(|(key, stated)| (key, stated)))
    }
}

impl Coordinator {
    pub(crate) async fn stop_waiting(&self, worker: Option<i64>) {
        if let Some(worker) = worker {
            self.count_silence_afresh(worker).await;
        }
    }
}

#[cfg(test)]
pub mod tests {
    use std::sync::Arc;
    use std::time::Duration;

    use brig_domain::{
        AttachmentLabel, Cause, Move, NewMove, Progress, Stage, TaskFilter, TaskId, TaskState,
    };
    use brig_proto::host::{EditTaskRequest, Priority};
    use brig_proto::worker::{self, ChecksResult, RefusalReason, VerdictRequest};
    use jiff::Timestamp;

    use super::*;
    use crate::attachments::tests::{attach, guide};
    use crate::claims::tests::{
        add, cancel, live, lost_task, made, out_of_order, reason, release, served, standing, start,
    };
    use crate::claims::{ClaimEnd, WorkerCallError};
    use crate::declarations::tests::declare;
    use crate::implementing::tests::Building;
    use crate::moves::Accepted;
    use crate::moves::tests::{PASS, SAFE};
    use crate::waiting::Waited;
    use crate::waiting::tests::{held, say_stuck, wait};
    use crate::{ChangeError, Clock, Door};

    pub const IN_THE_OPEN_STAGE: [worker::Move; 3] = [
        worker::Move::Opened,
        worker::Move::Implement,
        worker::Move::Plan,
    ];
    pub const MINUTE: Duration = Duration::from_secs(60);
    const WAITING: (TaskState, Option<Stage>) = (TaskState::WaitingForReview, None);

    pub fn says(change: &str, commit: Option<&str>) -> worker::ChangeInVerdict {
        worker::ChangeInVerdict {
            change: change.into(),
            commit: commit.map(Into::into),
            should_be_read: commit.is_some(),
            ..Default::default()
        }
    }

    pub fn verdict(
        task_id: i64,
        recommendation: worker::Recommendation,
        changes: Vec<worker::ChangeInVerdict>,
        reasons_attachment_id: i64,
    ) -> NewMove {
        let request = VerdictRequest {
            task_id,
            recommendation: recommendation.into(),
            changes,
            reasons_attachment_id,
        };
        request.try_into().unwrap()
    }

    pub const OPEN: worker::Recommendation = worker::Recommendation::Open;
    pub const REVIEW_FIRST: worker::Recommendation = worker::Recommendation::ReviewFirst;

    impl Building {
        pub async fn gets_through(&self, change: &str, files: &[(&str, &str)]) -> String {
            let head = self.commits(files);
            let base = (change == "schema").then_some(&*self.start);
            self.implement(change, base, &head).await.unwrap();
            let checked = self.check(change, &head, ChecksResult::Pass).await;
            checked.unwrap();
            self.review(change, &[PASS, SAFE]).await.unwrap();
            head
        }

        pub async fn recommends(
            &self,
            recommendation: worker::Recommendation,
            changes: Vec<worker::ChangeInVerdict>,
        ) -> Result<Accepted, WorkerCallError> {
            let reasons = self.attach(AttachmentLabel::VerdictReasons).await;
            let made = verdict(self.task, recommendation, changes, reasons);
            self.coordinator().make_move(self.worker, made).await
        }

        pub async fn waits(clock: Clock) -> Self {
            let building = Self::planning(clock, &["schema", "api"]).await;
            let head = building.commits(&[("a", "a\n")]);
            building.implement_first(&head).await.unwrap();
            let changes = vec![says("schema", Some(&head)), says("api", None)];
            building.recommends(REVIEW_FIRST, changes).await.unwrap();
            building
        }

        pub async fn standing(&self) -> (TaskState, Option<Stage>) {
            standing(self.coordinator(), self.task).await
        }

        pub async fn verdict(&self) -> Option<Verdict> {
            let task = self.coordinator().task(TaskId(self.task)).await;
            task.unwrap().verdict
        }

        async fn is_silent(&self) -> [bool; 2] {
            let task = self.coordinator().task(TaskId(self.task)).await.unwrap();
            let workers = self.coordinator().workers().await.unwrap();
            let is_shown = task.summary.claim.unwrap().is_worker_silent;
            [is_shown, workers[0].is_silent]
        }
    }

    #[tokio::test]
    async fn after_a_verdict_to_open_the_pull_requests_or_a_revision_are_accepted() {
        let building = Building::of(&["schema", "api"]).await;
        let (coordinator, worker, task) = (building.coordinator(), building.worker, building.task);
        let schema = building.gets_through("schema", &[("a", "a\n")]).await;
        let api = building.gets_through("api", &[("b", "b\n")]).await;
        let before = (TaskState::Claimed, Some(Stage::Verdict));
        assert_eq!(building.standing().await, before);
        assert_eq!(building.verdict().await, None);

        let reasons = building.attach(AttachmentLabel::VerdictReasons).await;
        let mut read = says("api", Some(&api));
        read.files = vec!["b".into()];
        let mut changes = vec![read.clone(), says("schema", Some(&schema))];
        let moves = building.count_of_moves().await;
        let expected = Progress {
            stage: Some(Stage::Open),
            change: None,
            round: None,
            accepted_next: vec![Move::Opened, Move::Implement, Move::Plan],
            is_sent_back: false,
        };
        for _ in 0..2 {
            let made = verdict(task, OPEN, changes.clone(), reasons);
            let accepted = coordinator.make_move(worker, made).await.unwrap();
            assert_eq!(accepted.progress, Some(expected.clone()));
            changes.reverse();
        }
        assert_eq!(building.count_of_moves().await, moves + 1);
        let after = (TaskState::Claimed, Some(Stage::Open));
        assert_eq!(building.standing().await, after);

        let refused = [
            building.recommends(REVIEW_FIRST, changes).await,
            building.check("api", &api, ChecksResult::Pass).await,
            building.check("web", &api, ChecksResult::Pass).await,
            building.review("schema", &[PASS]).await,
        ];
        for refused in refused {
            let expected = (RefusalReason::VerdictAccepted, IN_THE_OPEN_STAGE.to_vec());
            assert_eq!(out_of_order(refused), expected);
        }
        let raise = |level| {
            move |request: &mut worker::DeclareRequest| {
                request.touches_interface = false;
                request.risk_level = Some(level);
            }
        };
        let refused = declare(coordinator, worker, task, "api", raise(3)).await;
        assert_eq!(reason(refused), RefusalReason::VerdictAccepted);
        let same = declare(coordinator, worker, task, "api", raise(1)).await;
        same.unwrap();
        assert_eq!(building.count_of_moves().await, moves + 1);
        assert_eq!(building.stages().await, [None, None]);

        let shown = building.verdict().await.unwrap();
        assert_eq!(shown.worker, "ada");
        assert_eq!(shown.recommendation, Recommendation::Open);
        assert_eq!(shown.causes, []);
        assert_eq!(shown.reasons, AttachmentId(reasons));
        assert_eq!(shown.feedback, None);
        let covered = shown.changes.into_iter().map(|(key, said)| {
            let commit = said.commit.unwrap().as_str().to_owned();
            (key.as_str().to_owned(), commit, said.files)
        });
        let covered: Vec<_> = covered.collect();
        let expected = [
            ("schema".into(), schema, vec![]),
            ("api".into(), api, vec!["b".into()]),
        ];
        assert_eq!(covered, expected);
        release(coordinator, task).await.unwrap();
        assert_eq!(building.verdict().await, None);
    }

    #[tokio::test]
    async fn a_cause_from_either_side_refuses_open_and_is_kept_with_a_review() {
        let building = Building::of(&["schema", "api"]).await;
        let (coordinator, worker, task) = (building.coordinator(), building.worker, building.task);
        let schema = building.gets_through("schema", &[(".envrc", "a\n")]).await;
        let api = building.gets_through("api", &[("b", "b\n")]).await;
        let call = |request: &mut worker::DeclareRequest| {
            request.touches_interface = false;
            request.judgement_call = Some(worker::JudgementCall {
                kind: worker::JudgementCallKind::Design.into(),
                chosen: "Two".into(),
                rejected: "One".into(),
            });
        };
        let declared = declare(coordinator, worker, task, "schema", call).await;
        declared.unwrap();
        let mut stated = says("api", Some(&api));
        stated.causes = vec![worker::Cause::FindingOpen.into()];
        let changes = vec![says("schema", Some(&schema)), stated];

        let refused = building.recommends(OPEN, changes.clone()).await;
        let Err(WorkerCallError::Refused { refusal, .. }) = refused else {
            panic!("{refused:?}");
        };
        assert_eq!(refusal.reason(), RefusalReason::CauseForReview);
        let cause = |cause: worker::Cause| vec![cause.into()];
        let expected = [
            worker::CausesOfChange {
                change: Some("schema".into()),
                said_by_worker: cause(worker::Cause::JudgementCall),
                found_by_coordinator: cause(worker::Cause::WatchedPath),
            },
            worker::CausesOfChange {
                change: Some("api".into()),
                said_by_worker: cause(worker::Cause::FindingOpen),
                found_by_coordinator: vec![],
            },
        ];
        assert_eq!(refusal.causes, expected);
        let before = (TaskState::Claimed, Some(Stage::Verdict));
        assert_eq!(building.standing().await, before);

        let accepted = building.recommends(REVIEW_FIRST, changes).await.unwrap();
        assert!(accepted.progress.unwrap().waits_for_review());
        let kept = building.verdict().await.unwrap().causes;
        let found: Vec<Vec<_>> = kept
            .iter()
            .map(|on| on.causes.iter().copied().collect())
            .collect();
        let expected = [
            vec![Cause::JudgementCall, Cause::WatchedPath],
            vec![Cause::FindingOpen],
        ];
        assert_eq!(found, expected);
    }

    #[tokio::test]
    async fn a_verdict_is_refused_before_the_plan_on_a_report_task_and_for_its_values() {
        let building = Building::of(&["schema"]).await;
        let (coordinator, worker, task) = (building.coordinator(), building.worker, building.task);
        let head = building.commits(&[("a", "a\n")]);
        let of = |commit: &str| vec![says("schema", Some(commit))];
        let refused = building.recommends(REVIEW_FIRST, of(&head)).await;
        let not_built = RefusalReason::ChangeNotImplemented;
        let accepted_next = vec![worker::Move::Implement, worker::Move::Plan];
        let expected = (not_built, accepted_next);
        assert_eq!(out_of_order(refused), expected);
        let refused = building.recommends(OPEN, of(&head)).await;
        assert_eq!(reason(refused), RefusalReason::CauseForReview);
        building.implement_first(&head).await.unwrap();
        let refused = building.recommends(REVIEW_FIRST, of(&building.start)).await;
        let expected = vec![
            worker::Move::Implement,
            worker::Move::Checks,
            worker::Move::Verdict,
            worker::Move::Plan,
        ];
        let expected = (RefusalReason::CommitNotTheHead, expected);
        assert_eq!(out_of_order(refused), expected);
        let evidence = building.attach(AttachmentLabel::Evidence).await;
        let on_evidence = verdict(task, REVIEW_FIRST, of(&head), evidence);
        let refused = coordinator.make_move(worker, on_evidence).await;
        assert_eq!(reason(refused), RefusalReason::AttachmentLabel);

        release(coordinator, task).await.unwrap();
        start(coordinator, worker).await;
        let refused = building.recommends(REVIEW_FIRST, of(&head)).await;
        let expected = (RefusalReason::MoveOutOfOrder, vec![worker::Move::Plan]);
        assert_eq!(out_of_order(refused), expected);

        let served = served(Clock::system()).await;
        let coordinator = &served.coordinator;
        let task = add(coordinator, "web", Priority::Normal, &[]).await;
        let ada = live(coordinator, "ada").await;
        start(coordinator, ada).await;
        for (kind, label) in [
            (Move::Plan, AttachmentLabel::Plan),
            (Move::Verdict, AttachmentLabel::VerdictReasons),
        ] {
            let id = attach(coordinator, ada, task, label, "- Why")
                .await
                .unwrap();
            let answer = coordinator.make_move(ada, made(kind, task, id)).await;
            if kind == Move::Verdict {
                let expected = (RefusalReason::MoveOutOfOrder, vec![worker::Move::Report]);
                assert_eq!(out_of_order(answer), expected);
            }
        }
    }

    #[tokio::test]
    async fn a_task_that_waits_for_review_is_not_edited_and_still_waits_after_a_restart() {
        let building = Building::waits(Clock::system()).await;
        assert_eq!(building.standing().await, WAITING);
        let expected = [Some(Stage::Checks), Some(Stage::Implement)];
        assert_eq!(building.stages().await, expected);
        let coordinator = building.coordinator();
        let count = async |state| {
            let filter = TaskFilter {
                state: Some(state),
                ..TaskFilter::default()
            };
            coordinator.tasks(&filter).await.unwrap().len()
        };
        assert_eq!(count(TaskState::WaitingForReview).await, 1);
        assert_eq!(count(TaskState::Claimed).await, 0);
        let edit = EditTaskRequest {
            id: building.task,
            ..Default::default()
        };
        let edit = edit.try_into().unwrap();
        let refused = coordinator.edit_task(&edit, Door::Socket).await;
        assert!(matches!(refused, Err(ChangeError::TaskClaimed(_))));

        let before = building.verdict().await;
        let served = building.served.restart(async || {}).await;
        let coordinator = &served.coordinator;
        assert_eq!(standing(coordinator, building.task).await, WAITING);
        let task = coordinator.task(TaskId(building.task)).await.unwrap();
        assert_eq!(task.verdict, before);
        let moment = Duration::from_millis(1);
        let waited = wait(coordinator, building.worker, building.task, moment).await;
        assert_eq!(waited.unwrap(), Waited::NothingYet);
        let heard = coordinator.store.holders_to_hear_from().await.unwrap();
        assert_eq!(heard.len(), 0);
        let next = coordinator.next_task(building.worker).await.unwrap();
        let next = next.unwrap();
        assert!(!next.is_newly_claimed);
        let claim = next.task.summary.claim.unwrap();
        assert!(claim.progress.waits_for_review());
        cancel(coordinator, building.task).await.unwrap();
        let after = (TaskState::Cancelled, None);
        assert_eq!(standing(coordinator, building.task).await, after);
        let task = coordinator.task(TaskId(building.task)).await.unwrap();
        assert!(task.verdict.is_some());
    }

    #[tokio::test]
    async fn a_wait_holds_while_the_task_waits_for_review() {
        let building = Building::waits(Clock::system()).await;
        let (worker, task) = (building.worker, building.task);
        let coordinator = Arc::clone(&building.served.coordinator);
        let short = wait(&coordinator, worker, task, Duration::from_millis(1)).await;
        assert_eq!(short.unwrap(), Waited::NothingYet);
        say_stuck(&coordinator, worker, task, "And?").await.unwrap();
        let waiting = held(&coordinator, worker, task).await;
        coordinator.resume(worker, TaskId(task)).await.unwrap();
        tokio::task::yield_now().await;
        assert!(!waiting.is_finished());
        let guidance = guide(&coordinator, task, "Go on").await.unwrap();
        let guidance = AttachmentId(guidance);
        let told = Waited::AttachmentAdded(guidance);
        assert_eq!(waiting.await.unwrap().unwrap(), told);
        let read = coordinator.attachment_for_worker(worker, guidance).await;
        read.unwrap();

        let waiting = held(&coordinator, worker, task).await;
        release(&coordinator, task).await.unwrap();
        let lost = waiting.await.unwrap().unwrap_err();
        let WorkerCallError::NoLongerHeld(lost) = lost else {
            panic!("{lost:?}");
        };
        assert_eq!(lost, lost_task(task, ClaimEnd::Released));
    }

    #[tokio::test]
    async fn a_worker_whose_task_waits_for_review_is_not_silent_and_is_from_when_it_stops() {
        for is_cancelled in [false, true] {
            let (time, clock) = Clock::set_at(Timestamp::UNIX_EPOCH);
            let building = Building::waits(clock).await;
            let coordinator = building.coordinator();
            time.pass(20 * MINUTE);
            assert_eq!(building.is_silent().await, [false; 2]);
            let heard = coordinator.store.holders_to_hear_from().await.unwrap();
            assert_eq!(heard.len(), 0);

            let ended = if is_cancelled {
                cancel(coordinator, building.task).await
            } else {
                release(coordinator, building.task).await
            };
            ended.unwrap();
            time.pass(14 * MINUTE);
            assert!(!coordinator.silence().is_silent(building.worker));
            time.pass(MINUTE);
            assert!(coordinator.silence().is_silent(building.worker));
        }
    }
}
