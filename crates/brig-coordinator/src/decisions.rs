use std::sync::Arc;

use brig_domain::{AttachmentId, NewRejection, NewSendBack, TaskId, VerdictId};

use crate::workers::to_its_end;
use crate::{ChangeError, Coordinator, Door, ReadError, Update};

/// The last time the Operator sent a claimed Task back.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SentBack {
    /// The Attachment with the feedback.
    pub feedback: AttachmentId,
    /// Whether a Move was accepted since.
    pub is_taken_up: bool,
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
    pub name: String,
}

impl Coordinator {
    /// Whether a Task was ever given this Verdict, under any Claim.
    pub async fn has_verdict(&self, task: TaskId, verdict: VerdictId) -> Result<bool, ReadError> {
        Ok(self.store.has_verdict(task, verdict).await?)
    }

    /// Sends a Task back with feedback for the Worker that holds it, and records it. Gives the
    /// Attachment that holds the feedback. Once begun this runs to its end, also when the caller
    /// stops waiting for it.
    pub async fn send_back(
        self: &Arc<Self>,
        sent: &NewSendBack,
        door: Door,
    ) -> Result<(Decided, AttachmentId), ChangeError> {
        let (coordinator, sent) = (Arc::clone(self), sent.clone());
        to_its_end(async move {
            let silence = coordinator.silence();
            let decided = coordinator.store.send_back(&sent, &silence, door).await;
            let (answered, feedback) = decided?;
            Ok((coordinator.tell(answered, sent.task), feedback))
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
        let (coordinator, rejection) = (Arc::clone(self), rejection.clone());
        to_its_end(async move {
            let silence = coordinator.silence();
            let decided = coordinator.store.reject(&rejection, &silence, door).await;
            let decided = coordinator.tell(decided?, rejection.task);
            coordinator.tidy_up(Some(rejection.task)).await;
            Ok(decided)
        })
        .await
    }

    fn tell(&self, answered: AnsweredWorker, task: TaskId) -> Decided {
        self.stop_waiting(Some(answered.id));
        let is_listening = self.waits.is_held(answered.id);
        self.waits.look_again();
        self.feed.tell(Update::Task(task));
        self.heard.notify_one();
        Decided {
            worker: answered.name,
            is_listening,
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use brig_domain::{
        AttachmentLabel, Cause, Examination, HistoryFilter, Move, Outcome, Reviewer, Stage,
        TaskState, VerdictId,
    };
    use brig_proto::host::{Priority, RejectRequest, SendBackRequest};
    use brig_proto::worker::{self, ChecksResult, RefusalReason};

    use super::*;
    use crate::attachments::tests::guide;
    use crate::claims::tests::{
        add, cancel, everything_that_names_a_task, live, lost, lost_task, reason, release,
        standing, start,
    };
    use crate::claims::{ClaimEnd, Standing, WorkerCallError};
    use crate::declarations::tests::declare;
    use crate::implementing::tests::{Building, until};
    use crate::moves::tests::{PASS, SAFE};
    use crate::verdicts::tests::{MINUTE, OPEN, REVIEW_FIRST, says, verdict};
    use crate::waiting::Waited;
    use crate::waiting::tests::{held, say_stuck, wait};
    use crate::workers::tests::begin_and_leave;
    use crate::{Change, Clock, ReadError, Unknown};

    const MOMENT: Duration = Duration::from_millis(1);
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
        async fn current(&self) -> VerdictId {
            self.verdict().await.unwrap().id
        }

        async fn is_sent_back(&self) -> AttachmentId {
            let verdict = self.current().await;
            let sent = send_back(self.coordinator(), self.task, verdict, Door::Socket).await;
            sent.unwrap().1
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
    async fn the_feed_hears_of_a_decision_whose_caller_stopped_waiting() {
        for is_sent_back in [true, false] {
            let building = Building::waits(Clock::system()).await;
            let (coordinator, task) = (building.coordinator(), building.task);
            let verdict = building.current().await;
            let mut updates = coordinator.updates();
            begin_and_leave(&mut Box::pin(async {
                if is_sent_back {
                    let _ = send_back(coordinator, task, verdict, Door::Board).await;
                } else {
                    let _ = reject(coordinator, task, verdict, Door::Board).await;
                }
            }))
            .await;
            while updates.next().await != Some(Update::Task(TaskId(task))) {}
            let expected = if is_sent_back {
                SENT_BACK
            } else {
                (TaskState::Cancelled, None)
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
}
