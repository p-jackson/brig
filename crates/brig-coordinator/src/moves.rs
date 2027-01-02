use std::sync::Arc;

use brig_domain::{Move, NewMove, Progress};

use crate::claims::WorkerCallError;
use crate::decisions::Approved;
use crate::git::{OnOrigin, RegisteredCheckout};
use crate::store::CheckedBase;
use crate::workers::to_its_end;
use crate::{Coordinator, Update};

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Accepted {
    pub progress: Option<Progress>,
    pub round: Option<u32>,
    pub approved: Option<Approved>,
}

impl Coordinator {
    pub(crate) async fn make_move(
        self: &Arc<Self>,
        worker: i64,
        made: NewMove,
    ) -> Result<Accepted, WorkerCallError> {
        if made.commit_to_keep().is_some() {
            let report = Box::pin(self.fetch_and_hand_in(worker, &made));
            let accepted = self.answer(worker, report).await?;
            self.tell_of_a_move(&made).await;
            return Ok(accepted);
        }
        let coordinator = Arc::clone(self);
        to_its_end(async move {
            let at = coordinator.clock.now();
            let checked = coordinator.look_for_the_base_again(worker, &made).await;
            let store = &coordinator.store;
            let accepted = store.make_move(worker, &made, at, checked.as_ref());
            let accepted = coordinator.answer(worker, accepted).await?;
            coordinator.tell_of_a_move(&made).await;
            Ok(accepted)
        })
        .await
    }

    async fn look_for_the_base_again(&self, worker: i64, made: &NewMove) -> Option<CheckedBase> {
        if made.kind() != Move::Verdict {
            return None;
        }
        let found = self.store.unchecked_base(worker).await;
        let unchecked = found.unwrap_or_else(|error| {
            tracing::error!(%error, "could not read which base is not checked");
            None
        });
        let unchecked = unchecked.filter(|unchecked| unchecked.task == made.task)?;
        let checkout = RegisteredCheckout::at(&self.clock, &unchecked.checkout);
        let found = checkout.look_for(&unchecked.base, &unchecked.known_starts);
        Some(CheckedBase {
            was_found: found.await == OnOrigin::Yes,
            claim: unchecked.claim,
            base: unchecked.base,
        })
    }

    async fn tell_of_a_move(&self, made: &NewMove) {
        self.waits.look_again();
        if made.kind() == Move::Verdict {
            self.alerts.look_again();
        }
        self.feed.tell(Update::Task(made.task));
        if matches!(made.kind(), Move::Plan | Move::Report | Move::Opened) {
            self.tidy_up(Some(made.task)).await;
        }
    }
}

#[cfg(test)]
pub mod tests {
    use std::collections::BTreeMap;

    use brig_domain::{
        AttachmentId, AttachmentLabel, ChangeKey, Examination, Outcome, Reviewer, Stage, TaskId,
    };
    use brig_proto::worker::{
        self, ChecksRequest, ChecksResult, RefusalReason, ReviewResult, ReviewerResult,
        SelfReviewRequest,
    };

    use super::*;
    use crate::attachments::tests::attach;
    use crate::claims::tests::{out_of_order, reason, release, start};
    use crate::declarations::tests::declare;
    use crate::implementing::tests::{Building, git};
    use crate::{HandedIn, TaskChange};

    pub const PASS: (worker::Reviewer, ReviewResult) = (worker::Reviewer::Code, ReviewResult::Pass);
    pub const SAFE: (worker::Reviewer, ReviewResult) =
        (worker::Reviewer::Security, ReviewResult::Pass);
    const EVERY_MOVE: [worker::Move; 3] = [
        worker::Move::Implement,
        worker::Move::Checks,
        worker::Move::SelfReview,
    ];

    fn checks(task_id: i64, change: &str, commit: &str, result: ChecksResult, id: i64) -> NewMove {
        let request = ChecksRequest {
            task_id,
            change: change.into(),
            commit: commit.into(),
            result: result.into(),
            checks_attachment_id: id,
        };
        request.try_into().unwrap()
    }

    fn passes(attachments: &[i64]) -> Vec<ReviewerResult> {
        let reviewers = [worker::Reviewer::Code, worker::Reviewer::Security];
        let results = reviewers.into_iter().zip(attachments);
        results
            .map(|(reviewer, &attachment_id)| ReviewerResult {
                reviewer: reviewer.into(),
                result: ReviewResult::Pass.into(),
                attachment_id,
            })
            .collect()
    }

    fn shown(accepted: &Accepted) -> (Stage, Option<&str>, Option<u32>) {
        let progress = accepted.progress.as_ref().unwrap();
        let change = progress.change.as_ref().map(ChangeKey::as_str);
        (progress.stage.unwrap(), change, progress.round)
    }

    impl Building {
        pub async fn check(
            &self,
            change: &str,
            commit: &str,
            result: ChecksResult,
        ) -> Result<Accepted, WorkerCallError> {
            let attachment = self.attach(AttachmentLabel::Checks).await;
            let made = checks(self.task, change, commit, result, attachment);
            self.coordinator().make_move(self.worker, made).await
        }

        pub async fn review(
            &self,
            change: &str,
            results: &[(worker::Reviewer, ReviewResult)],
        ) -> Result<Accepted, WorkerCallError> {
            let mut sent = Vec::new();
            for &(reviewer, result) in results {
                sent.push(ReviewerResult {
                    reviewer: reviewer.into(),
                    result: result.into(),
                    attachment_id: self.attach(AttachmentLabel::SelfReview).await,
                });
            }
            let made = self.reviewed(change, sent);
            self.coordinator().make_move(self.worker, made).await
        }

        fn reviewed(&self, change: &str, results: Vec<ReviewerResult>) -> NewMove {
            let request = SelfReviewRequest {
                task_id: self.task,
                change: change.into(),
                results,
            };
            request.try_into().unwrap()
        }

        pub async fn count_of_moves(&self) -> i64 {
            let moves = sqlx::query_scalar("SELECT count(*) FROM moves");
            let pool = self.coordinator().store.pool();
            moves.fetch_one(pool).await.unwrap()
        }

        pub async fn shows(&self) -> Vec<TaskChange> {
            let task = self.coordinator().task(TaskId(self.task)).await;
            task.unwrap().changes
        }

        pub async fn stages(&self) -> Vec<Option<Stage>> {
            let changes = self.shows().await.into_iter();
            changes.map(|change| change.stage).collect()
        }
    }

    #[tokio::test]
    async fn an_attachment_keeps_the_result_it_was_handed_in_with() {
        let building = Building::of(&["schema", "api"]).await;
        let (coordinator, task) = (building.coordinator(), TaskId(building.task));
        let moves = async || coordinator.moves_of_attachments(task).await.unwrap();
        let schema = building.commits(&[("a", "a\n")]);
        building.implement_first(&schema).await.unwrap();
        for result in [ChecksResult::Fail, ChecksResult::NoneFound] {
            building.check("schema", &schema, result).await.unwrap();
        }
        let shared = building.attach(AttachmentLabel::SelfReview).await;
        let both = [worker::Reviewer::Code, worker::Reviewer::Interface];
        let results = both.map(|reviewer| ReviewerResult {
            reviewer: reviewer.into(),
            result: ReviewResult::Pass.into(),
            attachment_id: shared,
        });
        let made = building.reviewed("schema", results.into());
        coordinator.make_move(building.worker, made).await.unwrap();
        let unused = building.attach(AttachmentLabel::Evidence).await;

        let handed_in = moves().await;
        assert!(!handed_in.contains_key(&AttachmentId(unused)));
        let shown = |handed_in: &BTreeMap<AttachmentId, HandedIn>| {
            let shown = handed_in.values().map(|handed_in| {
                let result = handed_in.result.clone();
                let result = result.map(|it| (it.round, it.outcomes, it.latest));
                (handed_in.change.clone(), result)
            });
            shown.collect::<Vec<_>>()
        };
        let code = Examination::Review(Reviewer::Code);
        let interface = Examination::Review(Reviewer::Interface);
        let about = Some("schema".to_owned());
        let of_checks = |round, outcome, latest: &[Examination]| {
            let outcomes = [(Examination::Checks, outcome)].into();
            let latest = latest.iter().copied().collect();
            (about.clone(), Some((round, outcomes, latest)))
        };
        let of_reviews = |latest: &[Examination]| {
            let outcomes = [(code, Outcome::Passed), (interface, Outcome::Passed)];
            let latest = latest.iter().copied().collect();
            (about.clone(), Some((2, outcomes.into(), latest)))
        };
        let expected = [
            (None, None),
            (about.clone(), None),
            of_checks(1, Outcome::NotPassed, &[]),
            of_checks(2, Outcome::NoneFound, &[Examination::Checks]),
            of_reviews(&[code, interface]),
        ];
        assert_eq!(shown(&handed_in), expected);
        assert!(handed_in.values().all(|it| it.is_under_latest_claim));

        release(coordinator, building.task).await.unwrap();
        let expected = [
            (None, None),
            (about.clone(), None),
            of_checks(1, Outcome::NotPassed, &[]),
            of_checks(2, Outcome::NoneFound, &[]),
            of_reviews(&[]),
        ];
        let handed_in = moves().await;
        assert_eq!(shown(&handed_in), expected);
        assert!(!handed_in.values().any(|it| it.is_under_latest_claim));
    }

    #[tokio::test]
    async fn a_later_round_replaces_only_the_reviews_it_holds() {
        let building = Building::of(&["schema"]).await;
        let (coordinator, task) = (building.coordinator(), TaskId(building.task));
        let head = building.commits(&[("a", "a\n")]);
        building.implement_first(&head).await.unwrap();
        let mut texts = Vec::new();
        let [code, interface] = [worker::Reviewer::Code, worker::Reviewer::Interface];
        let [passed, changes] = [ReviewResult::Pass, ReviewResult::Changes];
        for results in [
            vec![(code, changes), (interface, passed)],
            vec![(code, passed)],
        ] {
            let checked = building.check("schema", &head, ChecksResult::Pass).await;
            checked.unwrap();
            let shared = building.attach(AttachmentLabel::SelfReview).await;
            texts.push(AttachmentId(shared));
            let results = results
                .into_iter()
                .map(|(reviewer, result)| ReviewerResult {
                    reviewer: reviewer.into(),
                    result: result.into(),
                    attachment_id: shared,
                });
            let made = building.reviewed("schema", results.collect());
            coordinator.make_move(building.worker, made).await.unwrap();
        }
        let [code, interface] = [Reviewer::Code, Reviewer::Interface];
        let moves = coordinator.moves_of_attachments(task).await.unwrap();
        let latest = |at: usize| moves[&texts[at]].result.clone().unwrap().latest;
        assert_eq!(latest(0), [Examination::Review(interface)].into());
        assert_eq!(latest(1), [Examination::Review(code)].into());

        let task = coordinator.task(task).await.unwrap();
        let reviews = task.changes[0].reviews.iter();
        let mut reviews: Vec<_> = reviews
            .map(|it| (it.reviewer, it.round, it.result.into(), it.is_current))
            .collect();
        reviews.sort_unstable_by_key(|(reviewer, ..)| *reviewer);
        let of_the_task = [
            (code, 2, Outcome::Passed, true),
            (interface, 1, Outcome::Passed, true),
        ];
        assert_eq!(reviews, of_the_task);
        let marks = &task.summary.claim.as_ref().unwrap().marks;
        let mark = marks.get(&Examination::Review(code));
        assert_ne!(mark, Some(&Outcome::NotPassed));
    }

    #[tokio::test]
    async fn each_checks_move_is_a_round_that_the_coordinator_numbers() {
        let building = Building::of(&["schema", "api"]).await;
        let coordinator = building.coordinator();
        let schema = building.commits(&[("a", "a\n")]);
        let refused = building.check("schema", &schema, ChecksResult::Pass).await;
        let not_implemented = RefusalReason::ChangeNotImplemented;
        let accepted_next = vec![worker::Move::Implement];
        assert_eq!(out_of_order(refused), (not_implemented, accepted_next));
        building.implement_first(&schema).await.unwrap();
        let api = building.commits(&[("b", "b\n")]);
        building.implement("api", None, &api).await.unwrap();

        let refused = building.check("schema", &api, ChecksResult::Pass).await;
        let accepted_next = vec![worker::Move::Implement, worker::Move::Checks];
        let not_the_head = (RefusalReason::CommitNotTheHead, accepted_next);
        assert_eq!(out_of_order(refused), not_the_head);
        let refused = building.check("web", &api, ChecksResult::Pass).await;
        assert_eq!(reason(refused), RefusalReason::NoSuchChange);

        let attachment = building.attach(AttachmentLabel::Checks).await;
        let failed = checks(
            building.task,
            "schema",
            &schema,
            ChecksResult::Fail,
            attachment,
        );
        let mut answers = Vec::new();
        for _ in 0..2 {
            let accepted = coordinator.make_move(building.worker, failed.clone());
            answers.push(accepted.await.unwrap());
        }
        assert_eq!(answers[0], answers[1]);
        assert_eq!(answers[0].round, Some(1));
        let expected = (Stage::Checks, Some("schema"), Some(1));
        assert_eq!(shown(&answers[0]), expected);

        let above = building.check("api", &api, ChecksResult::NoneFound).await;
        let above = above.unwrap();
        assert_eq!(above.round, Some(1));
        assert_eq!(shown(&above), expected);
        for round in [2, 3, 4] {
            let failed = building.check("schema", &schema, ChecksResult::Fail).await;
            assert_eq!(failed.unwrap().round, Some(round));
        }
        let passed = building.check("schema", &schema, ChecksResult::Pass).await;
        let passed = passed.unwrap();
        let expected = (Stage::SelfReview, Some("schema"), Some(5));
        assert_eq!(shown(&passed), expected);

        let served = building.served.restart(async || {}).await;
        let task = served.coordinator.next_task(building.worker).await.unwrap();
        let task = task.unwrap().task;
        assert_eq!(
            task.summary.claim.unwrap().progress,
            passed.progress.unwrap()
        );
        let latest: Vec<_> = task.changes.iter().map(|change| change.checks).collect();
        let latest: Vec<_> = latest.into_iter().map(Option::unwrap).collect();
        assert!(latest.iter().all(|checks| checks.is_current));
        assert_eq!([latest[0].round, latest[1].round], [5, 1]);
    }

    #[tokio::test]
    async fn a_self_review_waits_for_the_checks_and_for_every_reviewer() {
        let building = Building::of(&["schema"]).await;
        let head = building.commits(&[(".envrc", "a\n")]);
        let refused = building.review("schema", &[PASS]).await;
        assert_eq!(reason(refused), RefusalReason::ChangeNotImplemented);
        building.implement_first(&head).await.unwrap();
        let refused = building.review("schema", &[PASS, SAFE]).await;
        let accepted_next = vec![worker::Move::Implement, worker::Move::Checks];
        let not_passed = (RefusalReason::ChecksNotPassed, accepted_next);
        assert_eq!(out_of_order(refused), not_passed);
        let checked = building.check("schema", &head, ChecksResult::NoneFound);
        checked.await.unwrap();

        let refused = building.review("schema", &[PASS]).await.unwrap_err();
        let WorkerCallError::Refused { refusal, .. } = refused else {
            panic!("{refused:?}");
        };
        assert_eq!(refusal.reason(), RefusalReason::ReviewMissing);
        let missing: Vec<_> = refusal.missing_reviews().collect();
        assert_eq!(missing, [worker::Reviewer::Security], "a path matched");
        assert_eq!(refusal.accepted_next().collect::<Vec<_>>(), EVERY_MOVE);

        let changes = (worker::Reviewer::Code, ReviewResult::Changes);
        let accepted = building.review("schema", &[SAFE, changes]).await.unwrap();
        let expected = (Stage::SelfReview, Some("schema"), Some(1));
        assert_eq!(shown(&accepted), expected);
        let accepted_next = accepted.progress.unwrap().accepted_next;
        let expected = [Move::SelfReview, Move::Verdict, Move::Plan];
        assert_eq!(accepted_next[2..], expected);
        let accepted = building.review("schema", &[PASS, SAFE]).await.unwrap();
        assert_eq!(shown(&accepted), (Stage::Verdict, None, None));

        let [change] = &building.shows().await[..] else {
            panic!("there is one Change");
        };
        assert_eq!(change.stage, None);
        let required = [Reviewer::Code, Reviewer::Security];
        assert_eq!(change.required_reviews, required);
        let reviews = change.reviews.iter();
        let reviews: Vec<_> = reviews.map(|it| (it.reviewer, it.round)).collect();
        assert_eq!(reviews, required.map(|reviewer| (reviewer, 1)));
        assert!(change.reviews.iter().all(|review| review.is_current));
    }

    #[tokio::test]
    async fn a_self_review_rests_on_attachments_of_its_own() {
        let building = Building::of(&["schema"]).await;
        let coordinator = building.coordinator();
        let head = building.commits(&[("a", "a\n")]);
        building.implement_first(&head).await.unwrap();
        let checked = building.check("schema", &head, ChecksResult::Pass);
        checked.await.unwrap();
        let code = building.attach(AttachmentLabel::SelfReview).await;
        let results = |interface| {
            let result = |reviewer: worker::Reviewer, attachment_id| ReviewerResult {
                reviewer: reviewer.into(),
                result: ReviewResult::Pass.into(),
                attachment_id,
            };
            vec![
                result(worker::Reviewer::Interface, interface),
                result(worker::Reviewer::Code, code),
            ]
        };
        let evidence = building.attach(AttachmentLabel::Evidence).await;
        let made = building.reviewed("schema", results(evidence));
        let refused = coordinator.make_move(building.worker, made).await;
        assert_eq!(reason(refused), RefusalReason::AttachmentLabel);
        let refused = building.reviewed("schema", results(1_000));
        let refused = coordinator.make_move(building.worker, refused).await;
        assert_eq!(reason(refused), RefusalReason::NotAllowed);

        let interface = building.attach(AttachmentLabel::SelfReview).await;
        let mut sent = results(interface);
        let mut answers = Vec::new();
        for _ in 0..2 {
            let made = building.reviewed("schema", sent.clone());
            let accepted = coordinator.make_move(building.worker, made).await;
            answers.push(accepted.unwrap());
            sent.reverse();
        }
        assert_eq!(answers[0], answers[1]);
        assert_eq!(building.count_of_moves().await, 4);
        sent.pop();
        let made = building.reviewed("schema", sent.clone());
        let refused = coordinator.make_move(building.worker, made).await;
        assert_eq!(reason(refused), RefusalReason::AttachmentUsed);
    }

    #[tokio::test]
    async fn a_change_with_the_same_diff_on_a_revised_one_keeps_its_self_review() {
        let building = Building::of(&["schema", "api"]).await;
        let sandbox = building.sandbox();
        let schema = building.commits(&[("a", "a\n")]);
        let api = building.commits(&[("b", "b\n")]);
        building.implement_first(&schema).await.unwrap();
        building.implement("api", None, &api).await.unwrap();
        for (change, head) in [("schema", &schema), ("api", &api)] {
            building
                .check(change, head, ChecksResult::Pass)
                .await
                .unwrap();
            building.review(change, &[PASS]).await.unwrap();
        }
        assert_eq!(building.stages().await, [None, None]);

        git(&sandbox, &["checkout", "--quiet", &schema]);
        let schema = building.commits(&[("a", "other\n")]);
        building.implement_first(&schema).await.unwrap();
        let expected = [Some(Stage::Checks), Some(Stage::Implement)];
        assert_eq!(building.stages().await, expected);
        let refused = building.check("api", &api, ChecksResult::Pass).await;
        assert_eq!(reason(refused), RefusalReason::ChangeNotImplemented);

        git(&sandbox, &["cherry-pick", &api]);
        let rebuilt = git(&sandbox, &["rev-parse", "HEAD"]);
        building.implement("api", None, &rebuilt).await.unwrap();
        let expected = [Some(Stage::Checks); 2];
        assert_eq!(building.stages().await, expected);
        let api = &building.shows().await[1];
        assert!(!api.checks.unwrap().is_current);
        assert!(api.reviews[0].is_current);
        for (change, head) in [("api", &rebuilt), ("schema", &schema)] {
            building
                .check(change, head, ChecksResult::Pass)
                .await
                .unwrap();
        }
        let expected = [Some(Stage::SelfReview), None];
        assert_eq!(building.stages().await, expected);
        let shows = building.shows().await;
        assert!(!shows[0].reviews[0].is_current);
        assert_eq!(shows[1].checks.unwrap().round, 2);
        assert_eq!(shows[1].reviews[0].round, 1);
    }

    #[tokio::test]
    async fn a_declaration_makes_the_self_review_due_again_unless_it_is_a_judgement_call() {
        let building = Building::of(&["schema"]).await;
        let (coordinator, worker, task) = (building.coordinator(), building.worker, building.task);
        let head = building.commits(&[("a", "a\n")]);
        building.implement_first(&head).await.unwrap();
        let checked = building.check("schema", &head, ChecksResult::Pass);
        checked.await.unwrap();
        building.review("schema", &[PASS]).await.unwrap();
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
        assert_eq!(building.stages().await, [None]);

        for level in [2, 3] {
            let raise = |request: &mut worker::DeclareRequest| {
                request.touches_interface = false;
                request.risk_level = Some(level);
            };
            let declared = declare(coordinator, worker, task, "schema", raise).await;
            declared.unwrap();
            assert_eq!(building.stages().await, [Some(Stage::SelfReview)]);
            let reviewed = building.review("schema", &[PASS, SAFE]).await;
            assert_eq!(shown(&reviewed.unwrap()), (Stage::Verdict, None, None));
        }
        let declared = declare(coordinator, worker, task, "schema", |_| ()).await;
        declared.unwrap();
        let refused = building.review("schema", &[PASS, SAFE]).await;
        assert_eq!(reason(refused), RefusalReason::ReviewMissing);
        let looked = (worker::Reviewer::Interface, ReviewResult::CouldNotRun);
        let reviewed = building.review("schema", &[PASS, SAFE, looked]).await;
        assert_eq!(shown(&reviewed.unwrap()), (Stage::Verdict, None, None));
    }

    #[tokio::test]
    async fn later_rounds_and_two_reviewers_may_have_the_same_text() {
        let building = Building::of(&["schema", "api"]).await;
        let (coordinator, task) = (building.coordinator(), building.task);
        let attach = |label| attach(coordinator, building.worker, task, label, "- None\n");
        let head = building.commits(&[("Cargo.lock", "a\n"), (".envrc", "a\n")]);
        building.implement_first(&head).await.unwrap();
        let mut attached = Vec::new();
        for (round, result) in [(1, ChecksResult::Fail), (2, ChecksResult::Fail)] {
            let id = attach(AttachmentLabel::Checks).await.unwrap();
            assert_eq!(attach(AttachmentLabel::Checks).await.unwrap(), id);
            assert!(!attached.contains(&id));
            attached.push(id);
            let made = checks(task, "schema", &head, result, id);
            for _ in 0..2 {
                let accepted = coordinator.make_move(building.worker, made.clone());
                assert_eq!(accepted.await.unwrap().round, Some(round));
            }
        }
        let api = building.commits(&[("b", "b\n")]);
        building.implement("api", None, &api).await.unwrap();
        for (change, head) in [("schema", &head), ("api", &api)] {
            let id = attach(AttachmentLabel::Checks).await.unwrap();
            let made = checks(task, change, head, ChecksResult::Pass, id);
            coordinator.make_move(building.worker, made).await.unwrap();
        }

        let before = building.count_of_moves().await;
        let mut last = None;
        for reviews in 1..=2 {
            let ids = [
                attach(AttachmentLabel::SelfReview).await.unwrap(),
                attach(AttachmentLabel::SelfReview).await.unwrap(),
            ];
            assert_eq!(ids[0], ids[1]);
            assert_ne!(last.replace(ids[0]), Some(ids[0]));
            let made = building.reviewed("schema", passes(&ids));
            for _ in 0..2 {
                let accepted = coordinator.make_move(building.worker, made.clone());
                let accepted = accepted.await.unwrap();
                assert_eq!(shown(&accepted).1, Some("api"));
            }
            assert_eq!(building.count_of_moves().await, before + reviews);
        }
    }

    #[tokio::test]
    async fn a_self_review_made_again_after_a_declaration_is_not_taken_for_a_repeat() {
        let building = Building::of(&["schema"]).await;
        let (coordinator, worker, task) = (building.coordinator(), building.worker, building.task);
        let head = building.commits(&[("a", "a\n")]);
        building.implement_first(&head).await.unwrap();
        let checked = building.check("schema", &head, ChecksResult::Pass);
        checked.await.unwrap();
        let id = building.attach(AttachmentLabel::SelfReview).await;
        let other = building.attach(AttachmentLabel::SelfReview).await;
        let made = building.reviewed("schema", passes(&[id, other]));
        let accepted = coordinator.make_move(worker, made.clone()).await;
        assert_eq!(shown(&accepted.unwrap()).0, Stage::Verdict);
        let before = building.count_of_moves().await;

        for level in [2, 3] {
            let raise = |request: &mut worker::DeclareRequest| {
                request.touches_interface = false;
                request.risk_level = Some(level);
            };
            let declared = declare(coordinator, worker, task, "schema", raise).await;
            declared.unwrap();
            let refused = coordinator.make_move(worker, made.clone()).await;
            let expected = (RefusalReason::AttachmentUsed, EVERY_MOVE.to_vec());
            assert_eq!(out_of_order(refused), expected);
            assert_eq!(building.count_of_moves().await, before);
        }
        let refused = building.review("schema", &[PASS]).await;
        assert_eq!(reason(refused), RefusalReason::ReviewMissing);
        let reviewed = building.review("schema", &[PASS, SAFE]).await;
        assert_eq!(shown(&reviewed.unwrap()).0, Stage::Verdict);
    }

    #[tokio::test]
    async fn a_change_above_one_that_is_not_implemented_takes_no_move() {
        let building = Building::of(&["schema", "api", "web"]).await;
        let coordinator = building.coordinator();
        let head = building.commits(&[("a", "a\n")]);
        let evidence = building.attach(AttachmentLabel::Evidence).await;
        for made in [
            building.made("web", None, &head, evidence),
            checks(building.task, "web", &head, ChecksResult::Pass, evidence),
            building.reviewed("web", passes(&[evidence])),
        ] {
            let refused = coordinator.make_move(building.worker, made).await;
            let Err(WorkerCallError::Refused { refusal, .. }) = refused else {
                panic!("{refused:?}");
            };
            assert_eq!(refusal.reason(), RefusalReason::ChangeBelowNotImplemented);
            assert_eq!(refusal.change(), "schema");
            let accepted_next: Vec<_> = refusal.accepted_next().collect();
            assert_eq!(accepted_next, [worker::Move::Implement]);
        }
        building.implement_first(&head).await.unwrap();
    }

    #[tokio::test]
    async fn a_new_claim_starts_with_no_round_and_no_result() {
        let building = Building::of(&["schema"]).await;
        let (coordinator, worker) = (building.coordinator(), building.worker);
        let head = building.commits(&[("a", "a\n")]);
        building.implement_first(&head).await.unwrap();
        let checked = building.check("schema", &head, ChecksResult::Fail);
        checked.await.unwrap();
        release(coordinator, building.task).await.unwrap();
        start(coordinator, worker).await;
        let refused = building.check("schema", &head, ChecksResult::Pass).await;
        let expected = (RefusalReason::MoveOutOfOrder, vec![worker::Move::Plan]);
        assert_eq!(out_of_order(refused), expected);
        building.plans(&["schema"]).await;
        building.implement_first(&head).await.unwrap();
        let checked = building.check("schema", &head, ChecksResult::Fail).await;
        assert_eq!(checked.unwrap().round, Some(1));
    }
}
