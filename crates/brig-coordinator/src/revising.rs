use std::fs;
use std::sync::Arc;

use brig_domain::{AttachmentLabel, Cause, Recommendation, RiskLevel, Stage, TaskId};
use brig_proto::worker::{self, ChecksResult, DeclareRequest, PlannedChange, RefusalReason};

use crate::claims::WorkerCallError;
use crate::claims::tests::{out_of_order, reason, release, start};
use crate::declarations::tests::{declare, plan, planned};
use crate::implementing::tests::{Building, git, until};
use crate::moves::Accepted;
use crate::moves::tests::{PASS, SAFE};
use crate::verdicts::tests::{OPEN, REVIEW_FIRST, says};
use crate::{Task, TaskChange};

const LOW: worker::RiskLevel = worker::RiskLevel::Low;

impl Building {
    async fn revises(&self, changes: Vec<PlannedChange>) -> Result<Accepted, WorkerCallError> {
        let attachment = self.attach(AttachmentLabel::Plan).await;
        let made = plan(self.task, attachment, changes);
        self.coordinator().make_move(self.worker, made).await
    }

    async fn splits_into(&self, keys: &[&str]) -> Accepted {
        let changes = keys.iter().map(|key| planned(key, LOW)).collect();
        self.revises(changes).await.unwrap()
    }

    async fn declares(&self, change: &str, add: impl FnOnce(&mut DeclareRequest)) {
        let request = |request: &mut DeclareRequest| {
            request.touches_interface = false;
            add(request);
        };
        let declared = declare(self.coordinator(), self.worker, self.task, change, request);
        declared.await.unwrap();
    }

    async fn shown(&self) -> Task {
        let task = self.coordinator().task(TaskId(self.task)).await;
        task.unwrap()
    }

    async fn has_a_stack(keys: &[&str]) -> (Self, Vec<String>) {
        let building = Self::of(keys).await;
        let mut heads = Vec::new();
        for key in keys {
            let head = building.gets_through(key, &[(key, "a\n")]).await;
            heads.push(head);
        }
        assert_eq!(building.stages().await, vec![None; keys.len()]);
        (building, heads)
    }

    async fn builds(&self, change: &str, base: Option<&str>, head: &str) {
        self.implement(change, base, head).await.unwrap();
        let checked = self.check(change, head, ChecksResult::Pass).await;
        checked.unwrap();
    }
}

fn hidden(building: &Building, key: &str, head: &str) -> String {
    format!("refs/brig/{}/{key} {head}", building.task)
}

fn keys(changes: &[TaskChange]) -> Vec<&str> {
    changes.iter().map(|change| &*change.key).collect()
}

fn dropped(task: &Task) -> Vec<&str> {
    let dropped = task.dropped_changes.iter();
    dropped.map(|change| &*change.key).collect()
}

fn money(request: &mut DeclareRequest) {
    request.sensitive_areas = vec![worker::SensitiveArea::Money.into()];
}

#[tokio::test]
async fn a_change_that_stays_keeps_its_results_and_one_that_is_dropped_loses_them() {
    let (building, heads) = Building::has_a_stack(&["schema", "api"]).await;
    let before = building.shows().await;
    assert_eq!(building.refs().len(), 2);
    let accepted = building.splits_into(&["schema", "web"]).await;
    let progress = accepted.progress.unwrap();
    assert_eq!(progress.stage, Some(Stage::Implement));
    assert_eq!(progress.change.unwrap().as_str(), "web");

    let shown = building.shown().await;
    assert_eq!(shown.changes[0], before[0]);
    let web = &shown.changes[1];
    assert_eq!(web.key, "web");
    assert_eq!((&web.implemented, &web.checks), (&None, &None));
    assert_eq!(web.reviews, []);
    assert_eq!(dropped(&shown), [""; 0], "it gave no cause");
    assert_eq!(building.refs(), [hidden(&building, "schema", &heads[0])]);
    let plans = shown.attachments.iter();
    let plans = plans.filter(|each| each.label == AttachmentLabel::Plan);
    assert_eq!(plans.count(), 2);

    let (worker, task) = (building.worker, building.task);
    let gone = declare(building.coordinator(), worker, task, "api", |_| ()).await;
    assert_eq!(reason(gone), RefusalReason::NoSuchChange);
    let gone = building.implement("api", None, &heads[1]).await;
    assert_eq!(reason(gone), RefusalReason::NoSuchChange);
    let back = building.revises(vec![planned("schema", LOW), planned("api", LOW)]);
    let (refused, accepted_next) = out_of_order(back.await);
    assert_eq!(refused, RefusalReason::ChangeDropped);
    assert!(accepted_next.contains(&worker::Move::Plan));
    assert_eq!(keys(&building.shows().await), ["schema", "web"]);
}

#[tokio::test]
async fn a_revised_plan_adds_values_and_takes_none_away() {
    let (building, _) = Building::has_a_stack(&["schema"]).await;
    building.declares("schema", money).await;
    let refused = building.revises(vec![planned("schema", LOW)]).await;
    match refused.unwrap_err() {
        WorkerCallError::Refused { refusal, .. } => {
            let named = (refusal.reason(), refusal.field(), refusal.change());
            let expected = (RefusalReason::ValueLeftOut, "sensitive_areas", "schema");
            assert_eq!(named, expected);
        }
        error => panic!("{error:?}"),
    }
    let with_money = |level| {
        let mut change = planned("schema", level);
        change.values.as_mut().unwrap().sensitive_areas = vec![worker::SensitiveArea::Money.into()];
        vec![change]
    };
    let reviewed = building.review("schema", &[PASS, SAFE]).await;
    reviewed.unwrap();
    building.revises(with_money(LOW)).await.unwrap();
    assert_eq!(building.stages().await, [None]);
    let accepted = building.revises(with_money(worker::RiskLevel::Medium));
    let progress = accepted.await.unwrap().progress.unwrap();
    assert_eq!(progress.stage, Some(Stage::SelfReview));
    assert_eq!(progress.round, Some(1));
    let refused = building.revises(with_money(LOW)).await;
    assert_eq!(reason(refused), RefusalReason::RiskLowered);
    let shown = building.shows().await;
    assert_eq!(shown[0].values.risk_level, RiskLevel::Medium);
}

#[tokio::test]
async fn what_a_dropped_change_gave_to_review_stays_until_the_task_is_released() {
    let building = Building::of(&["schema", "api", "web", "jobs"]).await;
    let schema = building.gets_through("schema", &[("a", "a\n")]).await;
    let api = building.gets_through("api", &[(".envrc", "a\n")]).await;
    building.declares("web", money).await;
    let raise = |request: &mut DeclareRequest| {
        request.risk_level = Some(worker::RiskLevel::High.into());
        request.judgement_call = Some(worker::JudgementCall {
            kind: worker::JudgementCallKind::Design.into(),
            chosen: "Two".into(),
            rejected: "One".into(),
        });
    };
    building.declares("jobs", raise).await;
    building.splits_into(&["schema", "api", "web2"]).await;
    building.splits_into(&["schema"]).await;
    assert_eq!(building.stages().await, [None]);
    assert_eq!(building.refs(), [hidden(&building, "schema", &schema)]);

    let shown = building.shown().await;
    assert_eq!(dropped(&shown), ["web", "jobs", "api"]);
    assert_eq!(keys(&shown.changes), ["schema"]);
    let [web, jobs, of_api] = &shown.dropped_changes[..] else {
        panic!("{:?}", shown.dropped_changes);
    };
    assert_eq!(web.worker, "ada");
    assert_eq!(web.values.sensitive_areas.len(), 1);
    assert_eq!(jobs.values.judgement_calls[0].chosen, "Two");
    assert_eq!(of_api.watched_paths[0].files, [".envrc"]);
    let next = building.coordinator().next_task(building.worker).await;
    let next = next.unwrap().unwrap();
    assert_eq!(next.task.dropped_changes, shown.dropped_changes);

    let of_schema = vec![says("schema", Some(&schema))];
    let refused = building.recommends(OPEN, of_schema.clone()).await;
    let Err(WorkerCallError::Refused { refusal, .. }) = refused else {
        panic!("{refused:?}");
    };
    assert_eq!(refusal.reason(), RefusalReason::CauseForReview);
    let named: Vec<_> = refusal.causes.iter().map(|on| &*on.change).collect();
    assert_eq!(named, ["web", "jobs", "api"]);
    let with_a_dropped_one = vec![says("schema", Some(&schema)), says("api", Some(&api))];
    let refused = building.recommends(REVIEW_FIRST, with_a_dropped_one).await;
    assert_eq!(reason(refused), RefusalReason::NoSuchChange);

    building.recommends(REVIEW_FIRST, of_schema).await.unwrap();
    let verdict = building.verdict().await.unwrap();
    assert_eq!(verdict.recommendation, Recommendation::ReviewFirst);
    let causes = verdict.causes.into_iter().map(|on| {
        let causes: Vec<_> = on.causes.into_iter().collect();
        (on.change.to_string(), causes)
    });
    let causes: Vec<_> = causes.collect();
    let expected = [
        ("web".to_owned(), vec![Cause::SensitiveArea]),
        (
            "jobs".to_owned(),
            vec![Cause::HighRisk, Cause::JudgementCall],
        ),
        ("api".to_owned(), vec![Cause::WatchedPath]),
    ];
    assert_eq!(causes, expected);
    let refused = building.revises(vec![planned("schema", LOW)]).await;
    assert_eq!(reason(refused), RefusalReason::VerdictAccepted);

    release(building.coordinator(), building.task)
        .await
        .unwrap();
    assert_eq!(dropped(&building.shown().await), [""; 0]);
    start(building.coordinator(), building.worker).await;
    building.splits_into(&["api"]).await;
    let shown = building.shown().await;
    assert_eq!(
        (keys(&shown.changes), dropped(&shown)),
        (vec!["api"], vec![])
    );
}

#[tokio::test]
async fn a_change_that_moved_in_the_order_is_due_again_and_keeps_its_self_review() {
    let (building, heads) = Building::has_a_stack(&["schema", "api"]).await;
    building.splits_into(&["api", "schema"]).await;
    let due = [Some(Stage::Implement); 2];
    assert_eq!(building.stages().await, due);
    let refused = building.check("api", &heads[1], ChecksResult::Pass).await;
    assert_eq!(reason(refused), RefusalReason::ChangeNotImplemented);
    building.splits_into(&["schema", "api"]).await;
    assert_eq!(building.stages().await, [None; 2], "it is as it was built");

    building.splits_into(&["api"]).await;
    assert_eq!(building.stages().await, due[..1]);
    let of_api = vec![says("api", Some(&heads[1]))];
    let refused = building.recommends(REVIEW_FIRST, of_api).await;
    assert_eq!(reason(refused), RefusalReason::ChangeNotImplemented);
    let refused = building.implement("api", None, &heads[1]).await;
    assert_eq!(reason(refused), RefusalReason::NoBase);
    let sandbox = building.sandbox();
    git(&sandbox, &["checkout", "--quiet", &building.start]);
    let alone = building.commits(&[("api", "a\n")]);
    building.builds("api", Some(&building.start), &alone).await;
    assert_eq!(building.stages().await, [None], "its own diff is the same");
}

#[tokio::test]
async fn a_new_change_below_makes_the_ones_above_it_due_again() {
    let (building, heads) = Building::has_a_stack(&["schema", "api"]).await;
    building.splits_into(&["schema", "types", "api"]).await;
    let expected = [None, Some(Stage::Implement), Some(Stage::Implement)];
    assert_eq!(building.stages().await, expected);
    let refused = building.check("api", &heads[1], ChecksResult::Pass).await;
    assert_eq!(reason(refused), RefusalReason::ChangeBelowNotImplemented);
    building.builds("types", None, &heads[0]).await;
    let expected = [None, Some(Stage::SelfReview), None];
    assert_eq!(building.stages().await, expected, "it is on the head below");
}

#[tokio::test]
async fn the_changes_of_all_the_plans_of_a_claim_are_limited() {
    let building = Building::of(&["schema"]).await;
    for round in 0..4 {
        let keys: Vec<_> = (0..11).map(|each| format!("c{round}-{each}")).collect();
        let mut keys: Vec<_> = keys.iter().map(String::as_str).collect();
        keys.push("schema");
        building.splits_into(&keys).await;
    }
    let more = ["a", "b", "c", "d"].map(|key| planned(key, LOW));
    let refused = building.revises(more.to_vec()).await;
    assert_eq!(reason(refused), RefusalReason::TooManyChanges);
    assert_eq!(building.shows().await.len(), 12);
    building.revises(more[..3].to_vec()).await.unwrap();
}

#[tokio::test]
async fn the_ref_of_a_dropped_change_that_could_not_be_deleted_goes_later() {
    let (building, heads) = Building::has_a_stack(&["schema", "api"]).await;
    let (checkout, away) = (building.checkout(), building.directory.path().join("away"));
    fs::rename(&checkout, &away).unwrap();
    building.splits_into(&["schema"]).await;
    fs::rename(&away, &checkout).unwrap();
    assert_eq!(building.refs().len(), 2);
    let coordinator = building.coordinator();
    coordinator.tidy_up_after_the_last_run().await;
    assert_eq!(building.refs(), [hidden(&building, "schema", &heads[0])]);
    release(coordinator, building.task).await.unwrap();
    assert_eq!(building.refs(), [""; 0]);
}

#[tokio::test(flavor = "multi_thread")]
async fn an_implement_move_on_a_change_that_a_plan_moved_or_dropped_meanwhile_is_refused() {
    for (split, expected) in [
        (&["api", "schema"], RefusalReason::NoBase),
        (&["schema", "web"], RefusalReason::NoSuchChange),
        (&["web", "api"], RefusalReason::ChangeBelowNotImplemented),
    ] {
        let building = Building::of(&["schema", "api"]).await;
        let schema = building.gets_through("schema", &[("a", "a\n")]).await;
        let api = building.commits(&[("b", "b\n")]);
        building.sandbox_runs(
            "touch \"$HERE/begun\"\n\
             until test -e \"$HERE/go\"; do sleep 0.01; done\n\
             exec git upload-pack \"$SANDBOX\"",
        );
        let evidence = building.attach(AttachmentLabel::Evidence).await;
        let made = building.made("api", None, &api, evidence);
        let coordinator = Arc::clone(&building.served.coordinator);
        let worker = building.worker;
        let call = tokio::spawn(async move { coordinator.implement(worker, made).await });
        let here = building.directory.path();
        until(|| here.join("begun").exists()).await;
        building.splits_into(split).await;
        fs::write(here.join("go"), "").unwrap();
        assert_eq!(reason(call.await.unwrap()), expected);
        let kept = split.contains(&"schema");
        let kept = kept.then(|| hidden(&building, "schema", &schema));
        assert_eq!(building.refs(), Vec::from_iter(kept));
    }
}
