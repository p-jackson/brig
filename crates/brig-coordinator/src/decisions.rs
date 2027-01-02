use std::sync::Arc;

use brig_domain::{
    AttachmentId, CoveredCommits, NewApproval, NewRejection, NewSendBack, TaskId, VerdictId,
};

use crate::to_its_end::ToItsEnd;
use crate::{ChangeError, Coordinator, Door, ReadError, Update};

/// The last time the Operator sent a claimed Task back.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SentBack {
    /// The Attachment with the feedback.
    pub feedback: AttachmentId,
    /// Whether a Move was accepted since.
    pub is_taken_up: bool,
}

/// What the Operator approved, for the Worker that opens its pull requests.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Approved {
    /// The commits the approval covers, the lowest Change first.
    pub commits: CoveredCommits,
    /// The Attachments the host side wrote on the Task that its Worker has not read under this
    /// Claim, the oldest first.
    pub unread: Vec<AttachmentId>,
}

/// Whom a Decision was about, and whether they were told at once.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Decided {
    /// The name of the Worker whose Verdict was answered.
    pub worker: String,
    /// Whether a Session was listening for it.
    pub is_listening: bool,
}

pub struct AnsweredWorker {
    pub claim: i64,
    pub id: i64,
    pub is_listening: bool,
    pub name: String,
}

impl Coordinator {
    /// Whether a Task was ever given this Verdict, under any Claim.
    pub async fn has_verdict(&self, task: TaskId, verdict: VerdictId) -> Result<bool, ReadError> {
        Ok(self.store.has_verdict(task, verdict).await?)
    }

    /// Approves a Task, whose Worker then opens the pull requests of its Changes from the commits
    /// its Verdict covers, and records it as done at the board, which is the only door that may
    /// call this. Refused when a Change that the Verdict names has no commit. Once begun this runs
    /// to its end, also when the caller stops waiting for it.
    pub async fn approve(self: &Arc<Self>, approval: &NewApproval) -> Result<Decided, ChangeError> {
        let approval = *approval;
        self.to_its_end(move |coordinator| async move {
            let silence = coordinator.silence();
            let decided = coordinator
                .store
                .approve(&approval, &silence, &coordinator.waits);
            let decided = decided.await;
            Ok(coordinator.tell_decided(decided?, approval.task).await)
        })
        .await
    }

    /// Sends a Task back with feedback for the Worker that holds it, and records it. Gives the
    /// Attachment that holds the feedback. Once begun this runs to its end, also when the caller
    /// stops waiting for it.
    pub async fn send_back(
        self: &Arc<Self>,
        sent: &NewSendBack,
        door: Door,
    ) -> Result<(Decided, AttachmentId), ChangeError> {
        let sent = sent.clone();
        self.to_its_end(move |coordinator| async move {
            let silence = coordinator.silence();
            let store = &coordinator.store;
            let decided = store
                .send_back(&sent, &silence, &coordinator.waits, door)
                .await;
            let (answered, feedback) = decided?;
            Ok((
                coordinator.tell_decided(answered, sent.task).await,
                feedback,
            ))
        })
        .await
    }

    /// Rejects the Changes of a Task, which cancels it for good, and records it. Once begun this
    /// runs to its end, also when the caller stops waiting for it.
    pub async fn reject(
        self: &Arc<Self>,
        rejection: &NewRejection,
        door: Door,
    ) -> Result<Decided, ChangeError> {
        let rejection = rejection.clone();
        self.to_its_end(move |coordinator| async move {
            let silence = coordinator.silence();
            let store = &coordinator.store;
            let decided = store
                .reject(&rejection, &silence, &coordinator.waits, door)
                .await;
            let decided = coordinator.tell_decided(decided?, rejection.task).await;
            coordinator.tidy_up(Some(rejection.task)).await;
            Ok(decided)
        })
        .await
    }
}

impl ToItsEnd {
    async fn tell_decided(&self, answered: AnsweredWorker, task: TaskId) -> Decided {
        self.stop_waiting(Some(answered.id)).await;
        self.let_waits_look_again();
        self.tell(Update::Task(task));
        Decided {
            worker: answered.name,
            is_listening: answered.is_listening,
        }
    }
}

#[cfg(test)]
pub mod tests {
    use std::time::Duration;

    use brig_domain::{
        AttachmentLabel, Cause, ChangeInVerdict, ChangeKey, CoveredCommits, DecisionKind,
        Examination, HistoryFilter, Move, Outcome, Reviewer, Stage, TaskState, VerdictId,
    };
    use brig_proto::host::{Priority, RejectRequest, SendBackRequest};
    use brig_proto::worker::{self, ChecksResult, RefusalReason};

    use super::*;
    use crate::attachments::tests::guide;
    use crate::claims::tests::{
        add, cancel, everything_that_names_a_task, live, lost, lost_task, out_of_order, reason,
        release, standing, start,
    };
    use crate::claims::{ClaimEnd, Standing, WorkerCallError};
    use crate::declarations::tests::declare;
    use crate::implementing::tests::{Building, until};
    use crate::moves::tests::{PASS, SAFE};
    use crate::opening::opens;
    use crate::verdicts::tests::{IN_THE_OPEN_STAGE, MINUTE, OPEN, REVIEW_FIRST, says, verdict};
    use crate::waiting::Waited;
    use crate::waiting::tests::{held, say_stuck, wait};
    use crate::workers::tests::begin_and_leave;
    use crate::{Change, Clock, ReadError, Unknown};

    const MOMENT: Duration = Duration::from_millis(1);
    const OPENING: (TaskState, Option<Stage>) = (TaskState::Claimed, Some(Stage::Open));
    const SENT_BACK: (TaskState, Option<Stage>) = (TaskState::Claimed, Some(Stage::Implement));

    async fn send_back(
        coordinator: &Arc<Coordinator>,
        id: i64,
        verdict: VerdictId,
        door: Door,
    ) -> Result<(Decided, AttachmentId), ChangeError> {
        let request = SendBackRequest {
            id,
            verdict_id: verdict.0,
            text: "- Name it".into(),
        };
        let sent = NewSendBack::checked(request, 1_024).unwrap();
        coordinator.send_back(&sent, door).await
    }

    async fn approve(
        coordinator: &Arc<Coordinator>,
        id: i64,
        verdict: VerdictId,
    ) -> Result<Decided, ChangeError> {
        let task = TaskId(id);
        coordinator.approve(&NewApproval { task, verdict }).await
    }

    fn approved(commits: CoveredCommits) -> Approved {
        let unread = Vec::new();
        Approved { commits, unread }
    }

    fn commits(covered: &[(&str, &str)]) -> CoveredCommits {
        let covered = covered.iter().map(|&(change, commit)| {
            let stated = ChangeInVerdict {
                commit: Some(commit.parse().unwrap()),
                should_be_read: false,
                files: Vec::new(),
                causes: [].into(),
            };
            (ChangeKey::try_from(change.to_owned()).unwrap(), stated)
        });
        let covered: Vec<_> = covered.collect();
        CoveredCommits::of(covered.iter().map(|(change, stated)| (change, stated))).unwrap()
    }

    async fn reject(
        coordinator: &Arc<Coordinator>,
        id: i64,
        verdict: VerdictId,
        door: Door,
    ) -> Result<Decided, ChangeError> {
        let request = RejectRequest {
            id,
            verdict_id: verdict.0,
            reason: Some("- Not needed".into()),
        };
        coordinator.reject(&request.try_into().unwrap(), door).await
    }

    fn refused_for_feedback<T: std::fmt::Debug>(call: Result<T, WorkerCallError>) -> AttachmentId {
        let Err(WorkerCallError::Refused { refusal, .. }) = call else {
            panic!("{call:?}");
        };
        assert_eq!(refusal.reason(), RefusalReason::SentBack);
        let accepted_next: Vec<_> = refusal.accepted_next().collect();
        assert_eq!(accepted_next, [worker::Move::Implement, worker::Move::Plan]);
        AttachmentId(refusal.feedback_attachment_id.unwrap())
    }

    impl Building {
        pub async fn current(&self) -> VerdictId {
            self.verdict().await.unwrap().id
        }

        pub async fn is_sent_back(&self) -> AttachmentId {
            let verdict = self.current().await;
            let sent = send_back(self.coordinator(), self.task, verdict, Door::Socket).await;
            sent.unwrap().1
        }

        pub async fn is_approved(&self) {
            let verdict = self.current().await;
            let approved = approve(self.coordinator(), self.task, verdict).await;
            approved.unwrap();
        }

        pub async fn waits_with_all_built() -> (Self, [String; 2]) {
            let building = Self::of(&["schema", "api"]).await;
            let schema = building.gets_through("schema", &[("a", "a\n")]).await;
            let api = building.commits(&[("b", "b\n")]);
            building.implement("api", None, &api).await.unwrap();
            let changes = vec![says("schema", Some(&schema)), says("api", Some(&api))];
            building.recommends(REVIEW_FIRST, changes).await.unwrap();
            (building, [schema, api])
        }

        async fn claim(&self) -> crate::Claim {
            let task = self.coordinator().task(TaskId(self.task)).await.unwrap();
            task.summary.claim.unwrap()
        }

        async fn rounds(&self) -> Vec<u32> {
            let changes = self.shows().await.into_iter();
            changes
                .map(|change| change.checks.map_or(0, |checks| checks.round))
                .collect()
        }
    }

    #[tokio::test]
    async fn a_task_that_is_sent_back_goes_on_with_its_worker_and_another_verdict() {
        let building = Building::waits(Clock::system()).await;
        let (coordinator, worker, task) = (building.coordinator(), building.worker, building.task);
        let first = building.verdict().await.unwrap();
        let feedback = building.is_sent_back().await;
        assert_eq!(building.standing().await, SENT_BACK);
        let claim = building.claim().await;
        assert_eq!(claim.worker, "ada");
        assert!(claim.progress.is_sent_back);
        assert_eq!(
            (&claim.progress.change, claim.progress.round),
            (&None, None)
        );
        let standing = SentBack {
            feedback,
            is_taken_up: false,
        };
        assert_eq!(claim.sent_back, Some(standing));
        let answered = building.verdict().await.unwrap();
        assert_eq!((answered.id, answered.feedback), (first.id, Some(feedback)));
        let read = coordinator.attachment_for_worker(worker, feedback).await;
        let (attachment, text) = read.unwrap();
        assert_eq!(attachment.label, AttachmentLabel::Feedback);
        assert_eq!(attachment.worker, None);
        assert_eq!(text, "- Name it");

        let head = building.shows().await[0].implemented.clone().unwrap().head;
        let changes = vec![says("schema", Some(&head)), says("api", None)];
        let again = verdict(task, REVIEW_FIRST, changes.clone(), first.reasons.0);
        for refused in [
            coordinator.make_move(worker, again).await,
            building.recommends(REVIEW_FIRST, changes).await,
            building.check("schema", &head, ChecksResult::Pass).await,
            building.review("schema", &[PASS]).await,
        ] {
            assert_eq!(refused_for_feedback(refused), feedback);
        }
        let raise = |request: &mut worker::DeclareRequest| {
            request.touches_interface = false;
            request.risk_level = Some(worker::RiskLevel::Medium.into());
        };
        let declared = declare(coordinator, worker, task, "api", raise).await;
        declared.unwrap();
        assert!(building.claim().await.progress.is_sent_back);

        let api = building.gets_through("api", &[("b", "b\n")]).await;
        let claim = building.claim().await;
        assert!(!claim.progress.is_sent_back);
        assert!(claim.sent_back.unwrap().is_taken_up);
        let checked = building.check("schema", &head, ChecksResult::Pass).await;
        checked.unwrap();
        let review = building.review("schema", &[PASS, SAFE]).await;
        review.unwrap();
        assert_eq!(building.stages().await, [None, None]);
        let changes = vec![says("schema", Some(&head)), says("api", Some(&api))];
        let refused = building.recommends(OPEN, changes.clone()).await;
        let Err(WorkerCallError::Refused { refusal, .. }) = refused else {
            panic!("{refused:?}");
        };
        assert_eq!(refusal.reason(), RefusalReason::CauseForReview);
        let sent_back = worker::CausesOfChange {
            change: None,
            said_by_worker: vec![],
            found_by_coordinator: vec![worker::Cause::SentBack.into()],
        };
        assert_eq!(refusal.causes[0], sent_back);
        building.recommends(REVIEW_FIRST, changes).await.unwrap();

        let second = building.verdict().await.unwrap();
        assert_ne!(second.id, first.id);
        assert_eq!(second.feedback, None);
        assert_eq!(second.causes[0].change, None);
        assert!(second.causes[0].causes.contains(&Cause::SentBack));
        for refused in [
            send_back(coordinator, task, first.id, Door::Socket)
                .await
                .map(drop),
            reject(coordinator, task, first.id, Door::Socket)
                .await
                .map(drop),
        ] {
            let Err(ChangeError::NotTheCurrentVerdict {
                answered, current, ..
            }) = refused
            else {
                panic!("{refused:?}");
            };
            assert_eq!((answered, current), (first.id, second.id));
        }
        building.is_sent_back().await;
        assert_eq!(building.standing().await, SENT_BACK);
    }

    #[tokio::test]
    async fn a_claim_is_marked_by_the_changes_it_has_now_and_says_why_it_waits() {
        let marks = async |building: &Building| {
            let marks = building.claim().await.marks.into_iter();
            marks.collect::<Vec<_>>()
        };
        let code = Examination::Review(Reviewer::Code);
        let passed = [
            (Examination::Checks, Outcome::Passed),
            (code, Outcome::Passed),
        ];
        let building = Building::of(&["schema", "api"]).await;
        assert_eq!(marks(&building).await, []);
        let schema = building.gets_through("schema", &[("a", "a\n")]).await;
        let api = building.commits(&[("b", "b\n")]);
        building.implement("api", None, &api).await.unwrap();
        assert_eq!(marks(&building).await, []);
        let failed = building.check("api", &api, ChecksResult::Fail).await;
        failed.unwrap();
        let not_passed = [(Examination::Checks, Outcome::NotPassed)];
        assert_eq!(marks(&building).await, not_passed);

        building.plans(&["schema"]).await;
        let claim = building.claim().await;
        assert_eq!(claim.progress.stage, Some(Stage::Verdict));
        assert_eq!(marks(&building).await, passed, "`api` was dropped");
        assert_eq!(claim.causes, [].into());

        let mut said = says("schema", Some(&schema));
        said.causes = vec![worker::Cause::RoundsExhausted.into()];
        building.recommends(REVIEW_FIRST, vec![said]).await.unwrap();
        assert_eq!(marks(&building).await, passed);
        let causes = building.claim().await.causes;
        assert_eq!(causes, [Cause::RoundsExhausted].into());
        building.is_sent_back().await;
        assert_eq!(marks(&building).await, []);
        assert_eq!(building.claim().await.causes, [].into());

        let building = Building::waits(Clock::system()).await;
        let missing = [
            (Examination::Checks, Outcome::Missing),
            (code, Outcome::Missing),
        ];
        assert_eq!(marks(&building).await, missing);
        let causes = building.claim().await.causes;
        assert_eq!(causes, [Cause::NotThrough].into());
    }

    #[tokio::test]
    async fn results_stand_after_a_send_back_and_the_rounds_start_again() {
        let building = Building::of(&["schema", "api"]).await;
        let schema = building.gets_through("schema", &[(".envrc", "a\n")]).await;
        let head = building.commits(&[("b", "b\n")]);
        building.implement("api", None, &head).await.unwrap();
        for round in [1, 2, 3] {
            let failed = building.check("api", &head, ChecksResult::Fail).await;
            assert_eq!(failed.unwrap().round, Some(round));
        }
        let changes = vec![says("schema", Some(&schema)), says("api", Some(&head))];
        building.recommends(REVIEW_FIRST, changes).await.unwrap();
        building.is_sent_back().await;
        assert_eq!(building.stages().await, [None, Some(Stage::Checks)]);
        assert_eq!(building.rounds().await, [1, 3]);

        let building = Building {
            served: building.served.restart(async || {}).await,
            ..building
        };
        assert_eq!(building.standing().await, SENT_BACK);
        let head = building.commits(&[("b", "c\n")]);
        building.implement("api", None, &head).await.unwrap();
        let progress = building.claim().await.progress;
        assert_eq!(progress.stage, Some(Stage::Checks));
        assert_eq!(progress.round, None);
        assert_eq!(building.stages().await, [None, Some(Stage::Checks)]);
        for (result, round) in [(ChecksResult::Fail, 1), (ChecksResult::Pass, 2)] {
            let checked = building.check("api", &head, result).await;
            assert_eq!(checked.unwrap().round, Some(round));
        }
        building.review("schema", &[PASS, SAFE]).await.unwrap();
        building.review("api", &[PASS, SAFE]).await.unwrap();
        let reviewed = building.shows().await.into_iter();
        let reviewed: Vec<_> = reviewed.map(|change| change.reviews[0].round).collect();
        assert_eq!(reviewed, [1, 2]);
    }

    #[tokio::test]
    async fn a_plan_that_drops_a_change_is_accepted_after_a_send_back() {
        let building = Building::waits(Clock::system()).await;
        building.is_sent_back().await;
        building.plans(&["schema"]).await;
        assert!(!building.claim().await.progress.is_sent_back);
        assert_eq!(building.stages().await, [Some(Stage::Checks)]);
    }

    #[tokio::test]
    async fn a_release_takes_the_mark_away_with_the_claim() {
        let building = Building::waits(Clock::system()).await;
        let (coordinator, worker, task) = (building.coordinator(), building.worker, building.task);
        building.is_sent_back().await;
        release(coordinator, task).await.unwrap();
        assert_eq!(building.verdict().await, None);
        assert_eq!(start(coordinator, worker).await, task);
        assert_eq!(building.claim().await.sent_back, None);
        building.plans(&["schema"]).await;
        let head = building.gets_through("schema", &[("c", "c\n")]).await;
        let changes = vec![says("schema", Some(&head))];
        building.recommends(OPEN, changes).await.unwrap();
        let after = (TaskState::Claimed, Some(Stage::Open));
        assert_eq!(building.standing().await, after);
    }

    #[tokio::test]
    async fn a_rejected_task_is_cancelled_and_its_worker_holds_it_no_more() {
        let building = Building::waits(Clock::system()).await;
        let (worker, task) = (building.worker, building.task);
        let coordinator = Arc::clone(&building.served.coordinator);
        let current = building.verdict().await.unwrap();
        assert_eq!(building.refs().len(), 1);
        let waiting = held(&coordinator, worker, task).await;
        let decided = reject(&coordinator, task, current.id, Door::Socket).await;
        let expected = Decided {
            worker: "ada".into(),
            is_listening: true,
        };
        assert_eq!(decided.unwrap(), expected);
        let rejected = lost_task(task, ClaimEnd::Rejected);
        assert_eq!(lost(waiting.await.unwrap()), rejected);
        assert_eq!(building.refs(), Vec::<String>::new());

        let cancelled = (TaskState::Cancelled, None);
        assert_eq!(standing(&coordinator, task).await, cancelled);
        let shown = coordinator.task(TaskId(task)).await.unwrap();
        assert!(shown.summary.is_rejected);
        assert_eq!(shown.cancel_reason.as_deref(), Some("- Not needed"));
        assert_eq!(shown.verdict.map(|verdict| verdict.id), Some(current.id));
        let reasons = current.reasons.0;
        for told in everything_that_names_a_task(&coordinator, worker, task, reasons).await {
            assert_eq!(lost(told), rejected);
        }
        let told = coordinator.check_in(worker).await.unwrap();
        assert_eq!(told, Standing::Lost(rejected));

        let again = reject(&coordinator, task, current.id, Door::Socket).await;
        let state = TaskState::Cancelled;
        assert!(matches!(
            again,
            Err(ChangeError::TaskNotWaitingForReview { state: found, .. }) if found == state
        ));
        let other = add(&coordinator, "web", Priority::Normal, &[]).await;
        cancel(&coordinator, other).await.unwrap();
        let other = coordinator.task(TaskId(other)).await.unwrap();
        assert!(!other.summary.is_rejected);
    }

    #[tokio::test]
    async fn an_approval_that_waits_when_the_coordinator_stops_is_recorded() {
        let (building, _) = Building::waits_with_all_built().await;
        let (coordinator, task) = (Arc::clone(building.coordinator()), building.task);
        let verdict = building.current().await;
        let pool = coordinator.store.pool().clone();
        let holds_up_every_write = pool.begin_with("BEGIN IMMEDIATE").await.unwrap();
        begin_and_leave(&mut Box::pin(async {
            drop(approve(&coordinator, task, verdict).await);
        }))
        .await;
        let later = tokio::spawn(async move {
            Clock::system().sleep(Duration::from_millis(200)).await;
            holds_up_every_write.rollback().await.unwrap();
        });
        let building = building.restarted().await;
        assert!(later.is_finished(), "it stopped only after that write");
        assert_eq!(building.standing().await, OPENING);
    }

    #[tokio::test]
    async fn the_feed_hears_of_a_decision_whose_caller_stopped_waiting() {
        for decides in DecisionKind::WORDS {
            let decides = decides.parse::<DecisionKind>().unwrap();
            let (building, _) = Building::waits_with_all_built().await;
            let (coordinator, task) = (building.coordinator(), building.task);
            let verdict = building.current().await;
            let mut updates = coordinator.updates();
            begin_and_leave(&mut Box::pin(async {
                match decides {
                    DecisionKind::Approve => drop(approve(coordinator, task, verdict).await),
                    DecisionKind::SendBack => {
                        drop(send_back(coordinator, task, verdict, Door::Board).await);
                    }
                    DecisionKind::Reject => {
                        drop(reject(coordinator, task, verdict, Door::Board).await);
                    }
                }
            }))
            .await;
            while updates.next().await != Some(Update::Task(TaskId(task))) {}
            let expected = match decides {
                DecisionKind::Approve => OPENING,
                DecisionKind::SendBack => SENT_BACK,
                DecisionKind::Reject => (TaskState::Cancelled, None),
            };
            assert_eq!(standing(coordinator, task).await, expected);
        }
    }

    #[tokio::test]
    async fn only_a_task_that_waits_for_review_is_decided_on() {
        let building = Building::of(&["schema"]).await;
        let coordinator = building.coordinator();
        let head = building.gets_through("schema", &[("a", "a\n")]).await;
        let is_refused = async |expected| {
            let decisions = [
                approve(coordinator, building.task, VerdictId(1))
                    .await
                    .map(drop),
                send_back(coordinator, building.task, VerdictId(1), Door::Board)
                    .await
                    .map(drop),
                reject(coordinator, building.task, VerdictId(1), Door::Board)
                    .await
                    .map(drop),
            ];
            for refused in decisions {
                let Err(ChangeError::TaskNotWaitingForReview { state, .. }) = refused else {
                    panic!("{refused:?}");
                };
                assert_eq!(state, expected);
            }
        };
        is_refused(TaskState::Claimed).await;
        let changes = vec![says("schema", Some(&head))];
        building.recommends(OPEN, changes).await.unwrap();
        let to_open = building.current().await;
        let refused = send_back(coordinator, building.task, to_open, Door::Board).await;
        assert!(refused.is_err());
        let refused = approve(coordinator, building.task, to_open).await;
        assert!(refused.is_err());
        is_refused(TaskState::Claimed).await;
        release(coordinator, building.task).await.unwrap();
        is_refused(TaskState::Ready).await;
        let unknown = reject(coordinator, 99, to_open, Door::Board).await;
        assert!(matches!(
            unknown,
            Err(ChangeError::Unknown(Unknown::Task(TaskId(99))))
        ));
        let count = sqlx::query_scalar::<_, i64>("SELECT count(*) FROM decisions");
        let count = count.fetch_one(coordinator.store.pool()).await.unwrap();
        assert_eq!(count, 0);
    }

    #[tokio::test]
    async fn a_wait_ends_with_the_feedback_until_a_move_is_accepted() {
        let building = Building::waits(Clock::system()).await;
        let (worker, task) = (building.worker, building.task);
        let coordinator = Arc::clone(&building.served.coordinator);
        let verdict = building.current().await;
        let waiting = held(&coordinator, worker, task).await;
        let sent = send_back(&coordinator, task, verdict, Door::Socket).await;
        let (decided, feedback) = sent.unwrap();
        assert!(decided.is_listening);
        let told = Waited::SentBack(feedback);
        assert_eq!(waiting.await.unwrap().unwrap(), told);
        for _ in 0..2 {
            let again = wait(&coordinator, worker, task, MINUTE).await;
            assert_eq!(again.unwrap(), told);
            let read = coordinator.attachment_for_worker(worker, feedback).await;
            read.unwrap();
        }
        say_stuck(&coordinator, worker, task, "Which name?")
            .await
            .unwrap();
        let short = wait(&coordinator, worker, task, MOMENT).await;
        assert_eq!(short.unwrap(), Waited::NothingYet);
        coordinator.resume(worker, TaskId(task)).await.unwrap();
        building.plans(&["schema", "api"]).await;
        let after = wait(&coordinator, worker, task, MINUTE).await;
        assert_eq!(after.unwrap(), Waited::NotWaiting);
    }

    #[tokio::test]
    async fn a_send_back_answers_a_worker_that_said_it_was_stuck_before() {
        let building = Building::waits(Clock::system()).await;
        let (coordinator, worker, task) = (building.coordinator(), building.worker, building.task);
        let is_stuck = async || building.claim().await.is_stuck;
        let says_stuck = async || say_stuck(coordinator, worker, task, "No access").await;
        says_stuck().await.unwrap();
        assert!(is_stuck().await);
        let feedback = building.is_sent_back().await;
        assert!(!is_stuck().await);
        let read = coordinator.attachment_for_worker(worker, feedback).await;
        read.unwrap();
        for _ in 0..2 {
            let waited = wait(coordinator, worker, task, MINUTE).await;
            assert_eq!(waited.unwrap(), Waited::SentBack(feedback));
        }
        says_stuck().await.unwrap();
        assert!(is_stuck().await);
        let waited = wait(coordinator, worker, task, MOMENT).await;
        assert_eq!(waited.unwrap(), Waited::NothingYet);
        let shown = coordinator.task(TaskId(task)).await.unwrap();
        assert_eq!(shown.stuck_reasons.len(), 2);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn an_implement_move_begun_before_a_send_back_does_not_take_it_up() {
        let building = Building::of(&["schema", "api"]).await;
        let first = building.commits(&[("a", "a\n")]);
        building.implement_first(&first).await.unwrap();
        let second = building.commits(&[("a", "b\n")]);
        building.sandbox_runs(
            "touch \"$HERE/begun\"\n\
             until test -e \"$HERE/go\"; do sleep 0.01; done\n\
             exec git upload-pack \"$SANDBOX\"",
        );
        let evidence = building.attach(AttachmentLabel::Evidence).await;
        let made = || building.made("schema", Some(&building.start), &second, evidence);
        let (worker, late) = (building.worker, made());
        let coordinator = Arc::clone(&building.served.coordinator);
        let call = tokio::spawn(async move { coordinator.implement(worker, late).await });
        let here = building.directory.path();
        until(|| here.join("begun").exists()).await;
        let changes = vec![says("schema", Some(&first)), says("api", None)];
        building.recommends(REVIEW_FIRST, changes).await.unwrap();
        let feedback = building.is_sent_back().await;
        std::fs::write(here.join("go"), "").unwrap();
        assert_eq!(refused_for_feedback(call.await.unwrap()), feedback);
        assert!(!building.claim().await.sent_back.unwrap().is_taken_up);
        let head = building.shows().await[0].implemented.clone().unwrap().head;
        assert_eq!(head, first);

        let again = building.coordinator().implement(worker, made()).await;
        again.unwrap();
        assert!(building.claim().await.sent_back.unwrap().is_taken_up);
    }

    #[tokio::test]
    async fn a_decision_with_no_wait_held_is_told_to_the_next_session() {
        let building = Building::waits(Clock::system()).await;
        let (coordinator, worker, task) = (building.coordinator(), building.worker, building.task);
        guide(coordinator, task, "Go on").await.unwrap();
        let verdict = building.current().await;
        let sent = send_back(coordinator, task, verdict, Door::Socket).await;
        let (decided, feedback) = sent.unwrap();
        assert!(!decided.is_listening);
        let next = coordinator.next_task(worker).await.unwrap().unwrap();
        assert!(!next.is_newly_claimed);
        let claim = next.task.summary.claim.unwrap();
        assert_eq!(claim.sent_back.unwrap().feedback, feedback);
        assert_eq!(claim.progress.accepted_next, [Move::Implement, Move::Plan]);
        say_stuck(coordinator, worker, task, "And?").await.unwrap();
        let waited = wait(coordinator, worker, task, MINUTE).await;
        assert_eq!(waited.unwrap(), Waited::SentBack(feedback));
    }

    #[tokio::test]
    async fn a_worker_is_silent_counted_from_when_its_task_was_sent_back() {
        let (time, clock) = Clock::set_at(jiff::Timestamp::UNIX_EPOCH);
        let building = Building::waits(clock).await;
        time.pass(20 * MINUTE);
        building.is_sent_back().await;
        time.pass(14 * MINUTE);
        assert!(!building.claim().await.is_worker_silent);
        time.pass(MINUTE);
        assert!(building.claim().await.is_worker_silent);
    }

    #[tokio::test]
    async fn a_decision_is_kept_with_its_verdict_and_door_and_is_on_the_record() {
        let building = Building::waits(Clock::system()).await;
        let (coordinator, task_id) = (building.coordinator(), building.task);
        let first = building.current().await;
        let sent = send_back(coordinator, task_id, first, Door::Board).await;
        let (_, feedback) = sent.unwrap();
        building.plans(&["schema"]).await;
        let head = building.shows().await[0].implemented.clone().unwrap().head;
        let changes = vec![says("schema", Some(&head))];
        building.recommends(REVIEW_FIRST, changes).await.unwrap();
        let second = building.current().await;
        let rejected = reject(coordinator, task_id, second, Door::Socket).await;
        rejected.unwrap();

        let kept = sqlx::query_as::<_, (i64, String, String, Option<i64>, Option<String>)>(
            "SELECT verdict_id, kind, door, feedback_id, reason FROM decisions ORDER BY verdict_id",
        );
        let kept = kept.fetch_all(coordinator.store.pool()).await.unwrap();
        let (board, socket) = ("board".to_owned(), "socket".to_owned());
        let why = Some("- Not needed".to_owned());
        let expected = [
            (
                first.0,
                "send-back".to_owned(),
                board,
                Some(feedback.0),
                None,
            ),
            (second.0, "reject".to_owned(), socket, None, why.clone()),
        ];
        assert_eq!(kept, expected);

        let filter = HistoryFilter {
            task: Some(TaskId(task_id)),
            ..HistoryFilter::default()
        };
        let history: Result<_, ReadError> = coordinator.history(&filter).await;
        let recorded = history.unwrap().into_iter().skip(1);
        let recorded: Vec<_> = recorded.map(|entry| (entry.door, entry.change)).collect();
        let sent_back = Change::TaskSentBack {
            task_id,
            verdict_id: first.0,
            worker: "ada".into(),
            attachment_id: feedback.0,
        };
        let rejected = Change::TaskRejected {
            task_id,
            verdict_id: second.0,
            worker: "ada".into(),
            reason: why,
        };
        let expected = [(Door::Board, sent_back), (Door::Socket, rejected)];
        assert_eq!(recorded, expected);
    }

    #[tokio::test]
    async fn another_worker_that_takes_the_task_reads_the_old_feedback() {
        let building = Building::waits(Clock::system()).await;
        let task = building.task;
        let coordinator = &building.served.coordinator;
        let feedback = building.is_sent_back().await;
        release(coordinator, task).await.unwrap();
        let bob = live(coordinator, "bob").await;
        assert_eq!(coordinator.next_task(bob).await.unwrap().map(drop), None);
        start(coordinator, building.worker).await;
        let read = coordinator.attachment_for_worker(building.worker, feedback);
        read.await.unwrap();
        let refused = building.recommends(REVIEW_FIRST, vec![says("schema", None)]);
        let expected = RefusalReason::MoveOutOfOrder;
        assert_eq!(reason(refused.await), expected);
    }

    #[tokio::test]
    async fn an_approval_covers_the_commits_of_its_verdict_and_opens_no_other() {
        let (building, [schema, api]) = Building::waits_with_all_built().await;
        let (coordinator, task_id) = (building.coordinator(), building.task);
        assert_eq!(building.claim().await.approved, None);
        let given = building.verdict().await.unwrap();
        let covered = commits(&[("schema", &schema), ("api", &api)]);
        assert_eq!(given.commits(), Ok(covered.clone()));
        let decided = approve(coordinator, task_id, given.id).await.unwrap();
        let expected = Decided {
            worker: "ada".into(),
            is_listening: false,
        };
        assert_eq!(decided, expected);
        assert_eq!(building.standing().await, OPENING);

        let building = Building {
            served: building.served.restart(async || {}).await,
            ..building
        };
        let coordinator = building.coordinator();
        let claim = building.claim().await;
        assert_eq!(claim.approved, Some(approved(covered.clone())));
        let accepted_next = [Move::Opened, Move::Implement, Move::Plan];
        assert_eq!(claim.progress.accepted_next, accepted_next);
        assert_eq!(claim.causes, [].into());
        assert_eq!(claim.sent_back, None);

        let kept = sqlx::query_as::<_, (i64, String, String, String, Option<i64>)>(
            "SELECT verdict_id, kind, door, commits, feedback_id FROM decisions",
        );
        let kept = kept.fetch_all(coordinator.store.pool()).await.unwrap();
        let as_json = format!(
            r#"[{{"change":"schema","commit":"{schema}"}},{{"change":"api","commit":"{api}"}}]"#
        );
        let board = "board".to_owned();
        let expected = (given.id.0, "approve".to_owned(), board, as_json, None);
        assert_eq!(kept, [expected]);
        let history = coordinator.history(&HistoryFilter::default()).await;
        let last = history.unwrap().pop().unwrap();
        let approved = Change::TaskApproved {
            task_id,
            verdict_id: given.id.0,
            worker: "ada".into(),
            commits: covered,
        };
        assert_eq!((last.door, last.change), (Door::Board, approved));

        let of_schema = opens("schema", 7, &schema);
        for (changes, reason) in [
            (vec![of_schema.clone()], RefusalReason::ChangeNotOpened),
            (
                vec![of_schema.clone(), opens("api", 8, &schema)],
                RefusalReason::HeadNotJudged,
            ),
        ] {
            let refused = building.opens(&changes).await;
            let expected = (reason, IN_THE_OPEN_STAGE.to_vec());
            assert_eq!(out_of_order(refused), expected);
        }
        assert_eq!(building.standing().await, OPENING);
        let both = [of_schema, opens("api", 8, &api)];
        building.opens(&both).await.unwrap();
        let complete = (TaskState::Complete, None);
        assert_eq!(standing(coordinator, building.task).await, complete);
    }

    #[tokio::test]
    async fn the_database_keeps_no_approval_from_another_door_or_without_its_commits() {
        let (building, _) = Building::waits_with_all_built().await;
        let verdict = building.current().await.0;
        for values in [
            "'approve', 'socket', 1, '[]'",
            "'approve', 'board', 1, NULL",
            "'reject', 'board', 1, '[]'",
        ] {
            let insert = format!(
                "INSERT INTO decisions (verdict_id, kind, door, made_at_ms, commits)
                 VALUES ({verdict}, {values})"
            );
            let refused = sqlx::query(sqlx::AssertSqlSafe(insert))
                .execute(building.coordinator().store.pool())
                .await;
            assert!(refused.unwrap_err().to_string().contains("CHECK"));
        }
    }

    #[tokio::test]
    async fn a_verdict_with_an_unbuilt_change_is_not_approved_until_that_one_is_dropped() {
        let building = Building::waits(Clock::system()).await;
        let (coordinator, task) = (building.coordinator(), building.task);
        let first = building.current().await;
        let refused = approve(coordinator, task, first).await;
        let Err(ChangeError::NotBuilt {
            verdict, change, ..
        }) = refused
        else {
            panic!("{refused:?}");
        };
        assert_eq!((verdict, change.as_str()), (first, "api"));
        let waiting = (TaskState::WaitingForReview, None);
        assert_eq!(building.standing().await, waiting);

        let feedback = building.is_sent_back().await;
        building.plans(&["schema"]).await;
        let head = building.shows().await[0].implemented.clone().unwrap().head;
        let changes = vec![says("schema", Some(&head))];
        building.recommends(REVIEW_FIRST, changes).await.unwrap();
        for older in [
            approve(coordinator, task, first).await.map(drop),
            approve(coordinator, task, VerdictId(99)).await.map(drop),
        ] {
            assert!(matches!(
                older,
                Err(ChangeError::NotTheCurrentVerdict { .. })
            ));
        }
        building.is_approved().await;
        let claim = building.claim().await;
        let told = Approved {
            commits: commits(&[("schema", &head)]),
            unread: vec![feedback],
        };
        assert_eq!(claim.approved, Some(told));
        assert!(claim.sent_back.unwrap().is_taken_up);
        building.opens(&[opens("schema", 7, &head)]).await.unwrap();
    }

    #[tokio::test]
    async fn an_approved_task_takes_no_check_review_or_other_verdict_and_no_other_decision() {
        let (building, [schema, api]) = Building::waits_with_all_built().await;
        let (coordinator, worker, task) = (building.coordinator(), building.worker, building.task);
        let given = building.verdict().await.unwrap();
        let changes = vec![says("schema", Some(&schema)), says("api", Some(&api))];
        building.is_approved().await;

        let again = verdict(task, REVIEW_FIRST, changes.clone(), given.reasons.0);
        let repeated = coordinator.make_move(worker, again).await.unwrap();
        assert_eq!(repeated.progress.unwrap().stage, Some(Stage::Open));
        assert_eq!(repeated.approved, building.claim().await.approved);

        for refused in [
            building
                .check("api", &api, ChecksResult::Pass)
                .await
                .map(drop),
            building.review("schema", &[PASS]).await.map(drop),
            building.recommends(OPEN, changes.clone()).await.map(drop),
            building.recommends(REVIEW_FIRST, changes).await.map(drop),
        ] {
            let expected = (RefusalReason::VerdictAccepted, IN_THE_OPEN_STAGE.to_vec());
            assert_eq!(out_of_order(refused), expected);
        }
        let raise = |request: &mut worker::DeclareRequest| {
            request.touches_interface = false;
            request.risk_level = Some(worker::RiskLevel::High.into());
        };
        let declared = declare(coordinator, worker, task, "api", raise).await;
        assert_eq!(reason(declared), RefusalReason::VerdictAccepted);
        for refused in [
            approve(coordinator, task, given.id).await.map(drop),
            send_back(coordinator, task, given.id, Door::Socket)
                .await
                .map(drop),
            reject(coordinator, task, given.id, Door::Socket)
                .await
                .map(drop),
        ] {
            assert!(matches!(
                refused,
                Err(ChangeError::TaskNotWaitingForReview { .. })
            ));
        }
        assert_eq!(building.standing().await, OPENING);
        let count = sqlx::query_scalar::<_, i64>("SELECT count(*) FROM decisions");
        let count = count.fetch_one(coordinator.store.pool()).await.unwrap();
        assert_eq!(count, 1);
        let both = [opens("schema", 7, &schema), opens("api", 8, &api)];
        building.opens(&both).await.unwrap();
    }

    #[tokio::test]
    async fn what_was_decided_first_stands_when_an_approval_comes_after_it() {
        for is_rejected in [false, true] {
            let (building, _) = Building::waits_with_all_built().await;
            let (coordinator, task) = (building.coordinator(), building.task);
            let verdict = building.current().await;
            let expected = if is_rejected {
                let rejected = reject(coordinator, task, verdict, Door::Socket).await;
                rejected.unwrap();
                (TaskState::Cancelled, None)
            } else {
                building.is_sent_back().await;
                SENT_BACK
            };
            let late = approve(coordinator, task, verdict).await;
            assert!(matches!(
                late,
                Err(ChangeError::TaskNotWaitingForReview { .. })
            ));
            assert_eq!(standing(coordinator, task).await, expected);
        }
    }

    #[tokio::test]
    async fn one_of_two_approvals_sent_at_once_is_taken() {
        let (building, _) = Building::waits_with_all_built().await;
        let (coordinator, task) = (building.coordinator(), building.task);
        let verdict = building.current().await;
        let (first, second) = tokio::join!(
            approve(coordinator, task, verdict),
            approve(coordinator, task, verdict)
        );
        assert_eq!(usize::from(first.is_ok()) + usize::from(second.is_ok()), 1);
        assert_eq!(building.standing().await, OPENING);
    }

    #[tokio::test]
    async fn an_approval_goes_with_a_claim_that_is_released_or_cancelled() {
        for is_released in [true, false] {
            let (building, [schema, api]) = Building::waits_with_all_built().await;
            let task = building.task;
            let coordinator = &building.served.coordinator;
            building.is_approved().await;
            let end = if is_released {
                release(coordinator, task).await.unwrap();
                ClaimEnd::Released
            } else {
                cancel(coordinator, task).await.unwrap();
                ClaimEnd::Cancelled
            };
            let both = [opens("schema", 7, &schema), opens("api", 8, &api)];
            let told = lost(building.opens(&both).await);
            assert_eq!(told, lost_task(task, end));
            if is_released {
                assert_eq!(start(coordinator, building.worker).await, task);
                let claim = building.claim().await;
                assert_eq!(claim.approved, None);
                assert_eq!(claim.progress.stage, Some(Stage::Plan));
                let refused = building.opens(&both).await;
                assert_eq!(reason(refused), RefusalReason::MoveOutOfOrder);
            }
        }
    }

    #[tokio::test]
    async fn an_approval_answers_a_wait_and_every_session_after_it() {
        let (building, [schema, api]) = Building::waits_with_all_built().await;
        let (worker, task) = (building.worker, building.task);
        let coordinator = Arc::clone(&building.served.coordinator);
        let covered = commits(&[("schema", &schema), ("api", &api)]);
        let told = Waited::Approved(approved(covered.clone()));
        let says_stuck = async || say_stuck(&coordinator, worker, task, "No access").await;
        says_stuck().await.unwrap();
        let waiting = held(&coordinator, worker, task).await;
        let verdict = building.current().await;
        let decided = approve(&coordinator, task, verdict).await.unwrap();
        assert!(decided.is_listening);
        assert_eq!(waiting.await.unwrap().unwrap(), told);
        assert!(!building.claim().await.is_stuck);
        for _ in 0..2 {
            let again = wait(&coordinator, worker, task, MINUTE).await;
            assert_eq!(again.unwrap(), told);
        }
        let next = coordinator.next_task(worker).await.unwrap().unwrap();
        assert!(!next.is_newly_claimed);
        let claim = next.task.summary.claim.unwrap();
        assert_eq!(claim.approved, Some(approved(covered.clone())));

        says_stuck().await.unwrap();
        let short = wait(&coordinator, worker, task, MOMENT).await;
        assert_eq!(short.unwrap(), Waited::NothingYet);
        let claim = building.claim().await;
        assert!(claim.is_stuck);
        assert_eq!(claim.approved, Some(approved(covered)));
        let waiting = held(&coordinator, worker, task).await;
        coordinator.resume(worker, TaskId(task)).await.unwrap();
        assert_eq!(waiting.await.unwrap().unwrap(), told);
        let both = [opens("schema", 7, &schema), opens("api", 8, &api)];
        building.opens(&both).await.unwrap();
    }

    #[tokio::test]
    async fn an_approval_names_what_its_worker_has_not_read_until_it_has() {
        let (building, [schema, api]) = Building::waits_with_all_built().await;
        let (coordinator, worker, task) = (building.coordinator(), building.worker, building.task);
        let covered = commits(&[("schema", &schema), ("api", &api)]);
        let first = guide(coordinator, task, "- Mind the release").await;
        building.is_approved().await;
        let second = guide(coordinator, task, "- And the docs").await;
        let (first, second) = (AttachmentId(first.unwrap()), AttachmentId(second.unwrap()));
        for unread in [vec![first, second], vec![second], Vec::new()] {
            let read = unread.first().copied();
            let commits = covered.clone();
            let told = Approved { commits, unread };
            let waited = wait(coordinator, worker, task, MINUTE).await.unwrap();
            assert_eq!(waited, Waited::Approved(told.clone()));
            let next = coordinator.next_task(worker).await.unwrap().unwrap();
            assert_eq!(next.task.summary.claim.unwrap().approved, Some(told));
            if let Some(read) = read {
                let read = coordinator.attachment_for_worker(worker, read).await;
                read.unwrap();
            }
        }
    }

    #[tokio::test]
    async fn whether_a_session_was_listening_is_kept_with_the_decision() {
        for is_listening in [true, false] {
            let (building, _) = Building::waits_with_all_built().await;
            let coordinator = Arc::clone(&building.served.coordinator);
            let verdict = building.verdict().await.unwrap();
            assert_eq!(verdict.was_listening, None);
            let waiting = if is_listening {
                Some(held(&coordinator, building.worker, building.task).await)
            } else {
                None
            };
            let decided = approve(&coordinator, building.task, verdict.id).await;
            assert_eq!(decided.unwrap().is_listening, is_listening);
            if let Some(waiting) = waiting {
                waiting.await.unwrap().unwrap();
            }
            let verdict = building.verdict().await.unwrap();
            assert_eq!(verdict.was_listening, Some(is_listening));
        }
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn an_implement_move_begun_before_an_approval_leaves_it_as_it_is() {
        let building = Building::of(&["schema"]).await;
        let first = building.commits(&[("a", "a\n")]);
        building.implement_first(&first).await.unwrap();
        let second = building.commits(&[("a", "b\n")]);
        building.sandbox_runs(
            "touch \"$HERE/begun\"\n\
             until test -e \"$HERE/go\"; do sleep 0.01; done\n\
             exec git upload-pack \"$SANDBOX\"",
        );
        let evidence = building.attach(AttachmentLabel::Evidence).await;
        let late = building.made("schema", Some(&building.start), &second, evidence);
        let worker = building.worker;
        let coordinator = Arc::clone(&building.served.coordinator);
        let call = tokio::spawn(async move { coordinator.implement(worker, late).await });
        let here = building.directory.path();
        until(|| here.join("begun").exists()).await;
        let changes = vec![says("schema", Some(&first))];
        building.recommends(REVIEW_FIRST, changes).await.unwrap();
        building.is_approved().await;
        std::fs::write(here.join("go"), "").unwrap();
        let expected = (RefusalReason::VerdictAccepted, IN_THE_OPEN_STAGE.to_vec());
        assert_eq!(out_of_order(call.await.unwrap()), expected);
        assert_eq!(building.standing().await, OPENING);
        let head = building.shows().await[0].implemented.clone().unwrap().head;
        assert_eq!(head, first);
    }

    impl Building {
        async fn dropped_at(&self) -> Vec<bool> {
            let history = self.coordinator().history(&HistoryFilter::default()).await;
            let approvals = history.unwrap().into_iter();
            let approvals = approvals.filter(|it| matches!(it.change, Change::TaskApproved { .. }));
            approvals.map(|it| it.dropped_at.is_some()).collect()
        }

        async fn restarted(self) -> Self {
            Self {
                served: self.served.restart(async || {}).await,
                ..self
            }
        }
    }

    fn found_about_the_task<T: std::fmt::Debug>(
        call: Result<T, WorkerCallError>,
    ) -> Vec<worker::Cause> {
        let Err(WorkerCallError::Refused { refusal, .. }) = call else {
            panic!("{call:?}");
        };
        assert_eq!(refusal.reason(), RefusalReason::CauseForReview);
        assert_eq!(refusal.causes[0].change, None);
        refusal.causes[0].found_by_coordinator().collect()
    }

    #[tokio::test]
    async fn an_implement_move_drops_an_approval_and_asks_for_another() {
        let (building, [schema, api]) = Building::waits_with_all_built().await;
        let (worker, task) = (building.worker, building.task);
        let first = building.verdict().await.unwrap();
        building.is_approved().await;
        assert_eq!(building.dropped_at().await, [false]);
        assert!(!building.claim().await.was_approval_dropped);
        let mut updates = building.coordinator().updates();
        let later = building.commits(&[("b", "c\n")]);
        building.implement("api", None, &later).await.unwrap();
        assert_eq!(updates.next().await, Some(Update::Task(TaskId(task))));
        let before = [opens("schema", 7, &schema), opens("api", 8, &api)];

        let building = building.restarted().await;
        let coordinator = building.coordinator();
        let refused = building.opens(&before).await;
        assert_eq!(reason(refused), RefusalReason::MoveOutOfOrder);
        let next = coordinator.next_task(worker).await.unwrap().unwrap();
        let claim = next.task.summary.claim.unwrap();
        assert_eq!(claim.progress.stage, Some(Stage::Checks));
        assert_eq!((claim.approved, claim.sent_back), (None, None));
        assert!(claim.was_approval_dropped);
        let waited = wait(coordinator, worker, task, MINUTE).await;
        assert_eq!(waited.unwrap(), Waited::NotWaiting);
        let shown = building.verdict().await.unwrap();
        assert_eq!(shown.id, first.id);
        assert!(shown.approval_dropped_at.is_some());
        assert_eq!(building.dropped_at().await, [true]);
        let late = approve(coordinator, task, first.id).await;
        assert!(matches!(
            late,
            Err(ChangeError::TaskNotWaitingForReview { .. })
        ));

        building
            .check("api", &later, ChecksResult::Pass)
            .await
            .unwrap();
        building.review("api", &[PASS]).await.unwrap();
        assert_eq!(building.stages().await, [None, None]);
        let changes = vec![says("schema", Some(&schema)), says("api", Some(&later))];
        let refused = building.recommends(OPEN, changes.clone()).await;
        assert_eq!(
            found_about_the_task(refused),
            [worker::Cause::ApprovalDropped]
        );
        building.recommends(REVIEW_FIRST, changes).await.unwrap();
        let second = building.verdict().await.unwrap();
        assert_eq!(second.causes.len(), 1);
        assert_eq!(second.approval_dropped_at, None);
        assert_eq!(second.causes[0].causes, [Cause::ApprovalDropped].into());
        let causes = building.claim().await.causes;
        assert_eq!(causes, [Cause::ApprovalDropped].into());
        building.is_approved().await;
        assert_eq!(building.dropped_at().await, [true, false]);
        let refused = building.opens(&before).await;
        assert_eq!(reason(refused), RefusalReason::HeadNotJudged);
        let now = [opens("schema", 7, &schema), opens("api", 8, &later)];
        building.opens(&now).await.unwrap();
        assert_eq!(building.dropped_at().await, [true, false]);
    }

    #[tokio::test]
    async fn the_mark_of_a_dropped_approval_lasts_as_long_as_its_claim() {
        let (building, [schema, _]) = Building::waits_with_all_built().await;
        let (coordinator, task) = (building.coordinator(), building.task);
        building.is_approved().await;
        building.plans(&["schema"]).await;
        let of_schema = vec![says("schema", Some(&schema))];
        let found = async || {
            let refused = building.recommends(OPEN, of_schema.clone()).await;
            found_about_the_task(refused)
        };
        let (sent_back, dropped) = (worker::Cause::SentBack, worker::Cause::ApprovalDropped);
        assert_eq!(found().await, [dropped]);
        building
            .recommends(REVIEW_FIRST, of_schema.clone())
            .await
            .unwrap();
        building.is_sent_back().await;
        assert!(building.claim().await.was_approval_dropped);
        building.plans(&["schema"]).await;
        assert_eq!(found().await, [sent_back, dropped]);
        building
            .recommends(REVIEW_FIRST, of_schema.clone())
            .await
            .unwrap();
        building.is_approved().await;
        building.plans(&["schema"]).await;
        assert_eq!(building.dropped_at().await, [true, true]);
        assert_eq!(found().await, [sent_back, dropped]);

        release(coordinator, task).await.unwrap();
        assert_eq!(start(coordinator, building.worker).await, task);
        assert!(!building.claim().await.was_approval_dropped);
        building.plans(&["schema"]).await;
        let head = building.gets_through("schema", &[("d", "d\n")]).await;
        let changes = vec![says("schema", Some(&head))];
        building.recommends(OPEN, changes).await.unwrap();
        assert_eq!(building.dropped_at().await, [true, true]);
    }

    #[tokio::test]
    async fn an_approval_that_goes_with_its_claim_was_dropped_by_no_move() {
        let (building, _) = Building::waits_with_all_built().await;
        let (coordinator, task) = (building.coordinator(), building.task);
        building.is_approved().await;
        release(coordinator, task).await.unwrap();
        assert_eq!(start(coordinator, building.worker).await, task);
        building.plans(&["schema"]).await;
        assert!(!building.claim().await.was_approval_dropped);
        assert_eq!(building.dropped_at().await, [false]);
    }

    #[tokio::test]
    async fn dropping_a_verdict_to_open_marks_nothing() {
        let building = Building::of(&["schema"]).await;
        let first = building.gets_through("schema", &[("a", "a\n")]).await;
        let changes = vec![says("schema", Some(&first))];
        building.recommends(OPEN, changes).await.unwrap();
        let second = building.commits(&[("a", "b\n")]);
        building.implement_first(&second).await.unwrap();
        let claim = building.claim().await;
        assert_eq!(claim.progress.stage, Some(Stage::Checks));
        assert!(!claim.was_approval_dropped);
        let refused = building.opens(&[opens("schema", 7, &first)]).await;
        assert_eq!(reason(refused), RefusalReason::MoveOutOfOrder);
        let passed = building.check("schema", &second, ChecksResult::Pass).await;
        passed.unwrap();
        building.review("schema", &[PASS]).await.unwrap();
        let changes = vec![says("schema", Some(&second))];
        building.recommends(OPEN, changes).await.unwrap();
        let opened = building.opens(&[opens("schema", 7, &second)]).await;
        opened.unwrap();
    }

    #[tokio::test]
    async fn what_is_refused_or_changes_no_commit_leaves_an_approval_standing() {
        let (building, [schema, api]) = Building::waits_with_all_built().await;
        let (coordinator, worker, task) = (building.coordinator(), building.worker, building.task);
        building.is_approved().await;
        let later = building.commits(&[("b", "c\n")]);
        let refused = building.implement("api", Some(&later), &later).await;
        let expected = (
            RefusalReason::BaseNotTheHeadBelow,
            IN_THE_OPEN_STAGE.to_vec(),
        );
        assert_eq!(out_of_order(refused), expected);
        let plan = building.attach(AttachmentLabel::Plan).await;
        let made = building.made("api", None, &later, plan);
        let refused = coordinator.implement(worker, made).await;
        assert_eq!(reason(refused), RefusalReason::AttachmentLabel);
        say_stuck(coordinator, worker, task, "No access")
            .await
            .unwrap();
        coordinator.resume(worker, TaskId(task)).await.unwrap();
        let claim = building.claim().await;
        assert!(claim.approved.is_some() && !claim.was_approval_dropped);
        assert_eq!(building.standing().await, OPENING);
        let both = [opens("schema", 7, &schema), opens("api", 8, &api)];
        building.opens(&both).await.unwrap();
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn of_pull_requests_and_an_implement_move_at_once_one_is_taken() {
        for later_by in [0, 20, 25, 30, 35, 40, 50, 200] {
            let (building, [schema, api]) = Building::waits_with_all_built().await;
            building.is_approved().await;
            let both = [opens("schema", 7, &schema), opens("api", 8, &api)];
            let evidence = building.attach(AttachmentLabel::Evidence).await;
            let made = building.made("api", None, &api, evidence);
            let clock = Clock::system();
            let (opened, implemented) = tokio::join!(
                async {
                    clock.sleep(Duration::from_millis(later_by)).await;
                    building.opens(&both).await
                },
                building.coordinator().implement(building.worker, made)
            );
            assert_ne!(opened.is_ok(), implemented.is_ok());
            let is_complete = opened.is_ok();
            println!("after {later_by} ms the pull requests were taken: {is_complete}");
            assert_eq!(building.dropped_at().await, [!is_complete]);
            if !is_complete {
                let claim = building.claim().await;
                assert!(claim.approved.is_none() && claim.was_approval_dropped);
                let refused = building.opens(&both).await;
                assert_eq!(reason(refused), RefusalReason::MoveOutOfOrder);
            }
        }
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn an_implement_move_that_is_still_fetched_drops_nothing() {
        for its_caller_leaves in [true, false] {
            let (building, [schema, api]) = Building::waits_with_all_built().await;
            building.is_approved().await;
            let later = building.commits(&[("b", "c\n")]);
            building.sandbox_runs(
                "touch \"$HERE/begun\"\n\
                 until test -e \"$HERE/go\"; do sleep 0.01; done\n\
                 exec git upload-pack \"$SANDBOX\"",
            );
            let evidence = building.attach(AttachmentLabel::Evidence).await;
            let made = building.made("api", None, &later, evidence);
            let (coordinator, worker) = (Arc::clone(building.coordinator()), building.worker);
            let call = tokio::spawn(async move { coordinator.implement(worker, made).await });
            let here = building.directory.path();
            until(|| here.join("begun").exists()).await;
            assert_eq!(building.standing().await, OPENING);
            assert!(building.claim().await.approved.is_some());
            let both = [opens("schema", 7, &schema), opens("api", 8, &api)];
            if its_caller_leaves {
                call.abort();
                assert!(call.await.unwrap_err().is_cancelled());
                std::fs::write(here.join("go"), "").unwrap();
                assert!(building.claim().await.approved.is_some());
                building.opens(&both).await.unwrap();
            } else {
                building.opens(&both).await.unwrap();
                std::fs::write(here.join("go"), "").unwrap();
                assert_eq!(reason(call.await.unwrap()), RefusalReason::NoTaskHeld);
            }
            assert_eq!(building.dropped_at().await, [false]);
        }
    }

    #[tokio::test]
    async fn a_worker_is_silent_counted_from_when_its_task_was_approved() {
        let (time, clock) = Clock::set_at(jiff::Timestamp::UNIX_EPOCH);
        let building = Building::waits(clock).await;
        building.is_sent_back().await;
        building.plans(&["schema"]).await;
        let head = building.shows().await[0].implemented.clone().unwrap().head;
        let changes = vec![says("schema", Some(&head))];
        building.recommends(REVIEW_FIRST, changes).await.unwrap();
        time.pass(20 * MINUTE);
        building.is_approved().await;
        time.pass(14 * MINUTE);
        assert!(!building.claim().await.is_worker_silent);
        time.pass(MINUTE);
        assert!(building.claim().await.is_worker_silent);
    }

    #[tokio::test]
    async fn an_approval_ends_what_an_alert_says_and_silence_is_told_counted_from_it() {
        let (time, clock) = Clock::set_at(jiff::Timestamp::constant(1_000_000, 0));
        let building = Building::waits(clock).await;
        building.is_sent_back().await;
        building.plans(&["schema"]).await;
        let head = building.shows().await[0].implemented.clone().unwrap().head;
        let changes = vec![says("schema", Some(&head))];
        building.recommends(REVIEW_FIRST, changes).await.unwrap();
        let coordinator = building.coordinator();
        let causes = async || {
            let silence = coordinator.silence();
            let causes = coordinator.store.causes_for_an_alert(&silence, 15).await;
            let titles = causes.unwrap().into_iter().map(|cause| cause.alert.title());
            titles.collect::<Vec<_>>()
        };
        time.pass(20 * MINUTE);
        let review = "Brig: review needed";
        assert_eq!(causes().await, [review]);
        let said = say_stuck(coordinator, building.worker, building.task, "Well?").await;
        said.unwrap();
        assert_eq!(causes().await, ["Brig: Worker stuck", review]);
        time.pass(20 * MINUTE);
        assert_eq!(causes().await, ["Brig: Worker stuck", review]);
        building.is_approved().await;
        assert_eq!(causes().await, [""; 0]);
        time.pass(15 * MINUTE);
        assert_eq!(causes().await, ["Brig: Worker silent"]);
    }

    #[tokio::test]
    async fn a_look_between_an_answer_and_what_follows_it_tells_no_silence_and_loses_none() {
        for is_approved in [true, false] {
            let (time, clock) = Clock::set_at(jiff::Timestamp::constant(1_000_000, 0));
            let building = Building::waits(clock).await;
            if is_approved {
                building.is_sent_back().await;
                building.plans(&["schema"]).await;
                let head = building.shows().await[0].implemented.clone().unwrap().head;
                let changes = vec![says("schema", Some(&head))];
                building.recommends(REVIEW_FIRST, changes).await.unwrap();
            }
            let coordinator = building.coordinator();
            let silences = async || {
                let silence = coordinator.silence();
                let causes = coordinator.store.causes_for_an_alert(&silence, 15).await;
                let episodes = causes.unwrap().into_iter().map(|cause| cause.episode);
                episodes.collect::<Vec<_>>()
            };
            time.pass(120 * MINUTE);
            let (task, verdict) = (TaskId(building.task), building.current().await);
            let silence = coordinator.silence();
            assert!(silence.is_silent(building.worker));
            let (store, waits) = (&coordinator.store, &coordinator.waits);
            let answered = if is_approved {
                let approval = NewApproval { task, verdict };
                store.approve(&approval, &silence, waits).await.unwrap()
            } else {
                let request = SendBackRequest {
                    id: building.task,
                    verdict_id: verdict.0,
                    text: "- Name it".into(),
                };
                let sent = NewSendBack::checked(request, 1_024).unwrap();
                let sent = store.send_back(&sent, &silence, waits, Door::Socket);
                sent.await.unwrap().0
            };
            assert_eq!(silences().await, []);
            let told = coordinator.to_its_end(move |coordinator| async move {
                coordinator.tell_decided(answered, task).await
            });
            told.await;
            time.pass(14 * MINUTE);
            assert_eq!(silences().await, []);
            time.pass(MINUTE);
            let first = silences().await;
            assert_eq!(first.len(), 1);
            coordinator.check_in(building.worker).await.unwrap();
            time.pass(15 * MINUTE);
            let second = silences().await;
            assert_eq!(second.len(), 1);
            assert_ne!(first, second);
        }
    }
}
