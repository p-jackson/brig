use std::sync::Arc;
use std::time::Duration;

use brig_domain::{AttachmentLabel, NewRejection, TaskId};
use brig_proto::host::{EditTaskRequest, Priority, RejectRequest, TaskKind};
use brig_proto::worker::{self, ChecksResult, DeclareRequest};

use crate::alerts::tests::{Host, Told, Watching};
use crate::claims::tests::{add_in, cancel, hand_in_a_report, release, start};
use crate::implementing::tests::Building;
use crate::moves::tests::{PASS, SAFE};
use crate::server::tests::Served;
use crate::verdicts::tests::{MINUTE, OPEN, REVIEW_FIRST, says, verdict};
use crate::waiting::tests::say_stuck;
use crate::{Clock, Door};

const NOT_THROUGH: &str = "Brig: review needed: ada · Look · a Change is not through";
const AGAIN: &str = "Brig: review needed: ada · Look · sent back before, a Change is not through";

impl Host for Building {
    fn served(&self) -> &Served {
        &self.served
    }

    async fn restarted(self, clock: Clock) -> Self {
        Self {
            served: self.served.restart_with(clock, async || {}).await,
            ..self
        }
    }
}

impl Building {
    async fn waits_for(&self, heads: &[(&str, &str)]) {
        let changes = heads.iter().map(|&(change, head)| says(change, Some(head)));
        let accepted = self.recommends(REVIEW_FIRST, changes.collect()).await;
        accepted.unwrap();
    }

    async fn builds_schema(&self) -> String {
        let head = self.commits(&[("a", "a\n")]);
        self.implement_first(&head).await.unwrap();
        head
    }

    async fn goes_on_and_waits(&self, head: &str) {
        self.splits_into(&["schema"]).await;
        self.waits_for(&[("schema", head)]).await;
    }
}

async fn building(changes: &[&str]) -> Told<Building> {
    Told::hosted_by(async |clock, config| Building::configured(clock, config, changes).await).await
}

async fn waiting() -> (Told<Building>, String) {
    let told = building(&["schema"]).await;
    let head = told.host.builds_schema().await;
    told.host.waits_for(&[("schema", &head)]).await;
    (told, head)
}

#[tokio::test]
async fn a_verdict_that_waits_is_told_once_whatever_happens_while_it_waits() {
    let (mut told, head) = waiting().await;
    assert_eq!(told.new_ones().await, [NOT_THROUGH]);
    told = told.restart().await;
    told.time.sleep(600 * MINUTE);
    assert_eq!(told.new_ones().await, [""; 0]);

    let (worker, task) = (told.host.worker, told.host.task);
    let coordinator = Arc::clone(told.coordinator());
    let reasons = told.host.verdict().await.unwrap().reasons.0;
    let same = verdict(
        task,
        REVIEW_FIRST,
        vec![says("schema", Some(&head))],
        reasons,
    );
    coordinator.make_move(worker, same).await.unwrap();
    told.time.pass(60 * MINUTE);
    assert_eq!(told.new_ones().await, [""; 0]);

    say_stuck(&coordinator, worker, task, "Mallory")
        .await
        .unwrap();
    assert_eq!(told.new_ones().await, ["Brig: Worker stuck: ada · Look"]);
    coordinator.resume(worker, TaskId(task)).await.unwrap();
    told.time.pass(60 * MINUTE);
    assert_eq!(told.new_ones().await, [""; 0]);
}

#[tokio::test]
async fn one_that_waited_since_before_a_start_is_told_once() {
    let (mut told, _) = waiting().await;
    told = told.restart().await;
    assert_eq!(told.new_ones().await, [NOT_THROUGH]);
    told = told.restart().await;
    told.time.pass(60 * MINUTE);
    assert_eq!(told.new_ones().await, [""; 0]);
}

#[tokio::test]
async fn sent_back_and_waiting_again_is_told_again_with_the_causes_there_are_then() {
    let (mut told, head) = waiting().await;
    assert_eq!(told.new_ones().await, [NOT_THROUGH]);
    told.time.pass(10 * MINUTE);
    told.host.is_sent_back().await;
    assert_eq!(told.new_ones().await, [""; 0]);
    told.host.goes_on_and_waits(&head).await;
    assert_eq!(told.new_ones().await, [AGAIN]);

    told.host.is_sent_back().await;
    told.host.goes_on_and_waits(&head).await;
    told.time.pass(9 * MINUTE);
    assert_eq!(told.new_ones().await, [""; 0]);
    told.host.is_sent_back().await;
    let money = |request: &mut DeclareRequest| {
        request.sensitive_areas = vec![worker::SensitiveArea::Money.into()];
    };
    told.host.splits_into(&["schema"]).await;
    told.host.declares("schema", money).await;
    told.host.waits_for(&[("schema", &head)]).await;
    assert_eq!(told.new_ones().await, [""; 0]);
    told.time.pass(MINUTE);
    let expected = "Brig: review needed: ada · Look · Money, sent back before, a Change is not \
                    through";
    assert_eq!(told.new_ones().await, [expected]);
    told.time.pass(60 * MINUTE);
    assert_eq!(told.new_ones().await, [""; 0]);
}

#[tokio::test]
async fn two_tasks_of_one_worker_share_the_limit() {
    for still_waits in [true, false] {
        let (mut told, _) = waiting().await;
        assert_eq!(told.new_ones().await, [NOT_THROUGH]);
        let coordinator = Arc::clone(told.coordinator());
        cancel(&coordinator, told.host.task).await.unwrap();
        let other = add_in(
            &coordinator,
            "brig",
            TaskKind::PullRequest,
            Priority::Normal,
        )
        .await;
        let edit = EditTaskRequest {
            id: other,
            title: Some("Paint".into()),
            ..Default::default()
        };
        let edit = edit.try_into().unwrap();
        coordinator.edit_task(&edit, Door::Socket).await.unwrap();
        assert_eq!(start(&coordinator, told.host.worker).await, other);
        told.host.task = other;
        told.host.plans(&["schema"]).await;
        let head = told.host.builds_schema().await;
        told.host.waits_for(&[("schema", &head)]).await;
        told.time.pass(9 * MINUTE);
        assert_eq!(told.new_ones().await, [""; 0]);
        if !still_waits {
            cancel(&coordinator, other).await.unwrap();
        }
        told.time.pass(MINUTE);
        let of_the_other = "Brig: review needed: ada · Paint · a Change is not through";
        let expected = still_waits.then_some(of_the_other);
        assert_eq!(told.new_ones().await, Vec::from_iter(expected));
        told.time.pass(60 * MINUTE);
        assert_eq!(told.new_ones().await, [""; 0]);
    }
}

#[tokio::test]
async fn one_that_is_answered_or_gone_before_its_turn_is_not_told() {
    for end in ["approve", "send back", "reject", "release", "cancel"] {
        let (mut told, _) = waiting().await;
        let (coordinator, task) = (Arc::clone(told.coordinator()), told.host.task);
        match end {
            "approve" => told.host.is_approved().await,
            "send back" => drop(told.host.is_sent_back().await),
            "reject" => {
                let request = RejectRequest {
                    id: task,
                    verdict_id: told.host.current().await.0,
                    reason: None,
                };
                let rejection = NewRejection::try_from(request).unwrap();
                let rejected = coordinator.reject(&rejection, Door::Socket).await;
                rejected.unwrap();
            }
            "release" => release(&coordinator, task).await.unwrap(),
            _ => cancel(&coordinator, task).await.unwrap(),
        }
        assert_eq!(told.new_ones().await, [""; 0], "{end}");
        told.time.pass(10 * MINUTE);
        assert_eq!(told.new_ones().await, [""; 0], "{end}");
    }
}

#[tokio::test]
async fn an_approval_that_was_dropped_is_a_cause_of_the_next_one() {
    let (mut told, head) = waiting().await;
    assert_eq!(told.new_ones().await, [NOT_THROUGH]);
    told.host.is_approved().await;
    told.time.pass(10 * MINUTE);
    assert_eq!(told.new_ones().await, [""; 0]);
    told.host.goes_on_and_waits(&head).await;
    let expected = "Brig: review needed: ada · Look · an approval was dropped, a Change is not \
                    through";
    assert_eq!(told.new_ones().await, [expected]);
}

#[tokio::test]
async fn neither_a_refused_verdict_nor_one_to_open_nor_a_report_is_told() {
    let mut told = building(&["schema"]).await;
    let building = &told.host;
    let head = building.builds_schema().await;
    let schema = vec![says("schema", Some(&head))];
    let refused = building.recommends(OPEN, schema.clone()).await;
    refused.unwrap_err();
    let checked = building.check("schema", &head, ChecksResult::Pass).await;
    checked.unwrap();
    building.review("schema", &[PASS, SAFE]).await.unwrap();
    building.recommends(OPEN, schema).await.unwrap();
    assert_eq!(told.new_ones().await, [""; 0]);

    let mut told = Told::new().await;
    let (ada, task) = told.holder("ada").await;
    hand_in_a_report(told.coordinator(), ada, task).await;
    assert_eq!(told.new_ones().await, [""; 0]);
}

#[tokio::test]
async fn causes_of_every_change_are_named_once_and_in_no_word_of_the_worker() {
    let mut told = building(&["schema", "api", "jobs"]).await;
    let building = &told.host;
    building.watches("mallory/**", "Ask Grace").await;
    let files = [(".envrc", "a\n"), ("mallory/a", "a\n")];
    let schema = building.gets_through("schema", &files).await;
    let call = |kind: worker::JudgementCallKind| worker::JudgementCall {
        kind: kind.into(),
        chosen: "Mallory one".into(),
        rejected: "Mallory two".into(),
    };
    let of_jobs = |request: &mut DeclareRequest| {
        request.sensitive_areas = vec![worker::SensitiveArea::UnaskedScripts.into()];
        request.custom_sensitive_areas = vec!["mallory-area".into()];
    };
    building.declares("jobs", of_jobs).await;
    building.splits_into(&["schema", "api"]).await;
    for change in ["schema", "api"] {
        let design = |request: &mut DeclareRequest| {
            request.judgement_call = Some(call(worker::JudgementCallKind::Design));
        };
        building.declares(change, design).await;
    }
    let api = building.commits(&[("b", "b\n")]);
    building.implement("api", None, &api).await.unwrap();
    building
        .waits_for(&[("schema", &schema), ("api", &api)])
        .await;
    let expected = "Brig: review needed: ada · Look · Scripts that run unasked, \
                    a repository-defined Sensitive Area, a design Judgement Call, and 2 more";
    assert_eq!(told.new_ones().await, [expected]);
}

#[tokio::test]
async fn a_label_is_told_as_it_was_when_its_watched_path_matched() {
    let mut told = building(&["schema"]).await;
    let building = &told.host;
    building.watches("secret/**", "Ask Grace").await;
    let head = building.commits(&[("secret/a", "a\n")]);
    building.implement_first(&head).await.unwrap();
    building.waits_for(&[("schema", &head)]).await;
    let expected = "Brig: review needed: ada · Look · Ask Grace, a Change is not through";
    assert_eq!(told.new_ones().await, [expected]);
}

#[tokio::test]
async fn one_is_told_at_once_also_when_its_caller_has_gone_away() {
    for is_cut_off in [false, true] {
        let told = building(&["schema"]).await;
        let head = told.host.builds_schema().await;
        let watching = Watching::of(told);
        Clock::system().sleep(Duration::from_millis(50)).await;
        let building = &watching.told.host;
        let reasons = building.attach(AttachmentLabel::VerdictReasons).await;
        let said = vec![says("schema", Some(&head))];
        let made = verdict(building.task, REVIEW_FIRST, said, reasons);
        let call = building.coordinator().make_move(building.worker, made);
        if is_cut_off {
            tokio::select! {
                biased;
                _ = call => panic!("it was not cut off"),
                () = async {} => {}
            }
        } else {
            call.await.unwrap();
        }
        watching.until(&[NOT_THROUGH]).await;
    }
}
