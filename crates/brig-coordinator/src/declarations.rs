use std::sync::Arc;

use brig_domain::NewDeclaration;

use crate::claims::WorkerCallError;
use crate::{Coordinator, TaskChange, Update};

impl Coordinator {
    pub(crate) async fn declare(
        self: &Arc<Self>,
        worker: i64,
        declaration: NewDeclaration,
    ) -> Result<TaskChange, WorkerCallError> {
        self.to_its_end(move |coordinator| async move {
            let at = coordinator.clock.now();
            let declared = coordinator.store.declare(worker, &declaration, at);
            let declared = coordinator.answer(worker, declared).await?;
            coordinator.tell(Update::Task(declaration.task));
            Ok(declared)
        })
        .await
    }
}

#[cfg(test)]
pub mod tests {
    use brig_domain::{
        AttachmentLabel, ChangeValues, JudgementCall, Move, NewAttachment, NewMove, RiskLevel,
        Stage, TaskId, TaskState,
    };
    use brig_proto::host::{Priority, TaskKind};
    use brig_proto::worker::{
        self, AddAttachmentRequest, ChangeValues as Values, DeclareRequest, PlanRequest,
        PlannedChange, RefusalReason,
    };
    use jiff::Timestamp;

    use super::*;
    use crate::attachments::tests::attach;
    use crate::claims::tests::{
        add, add_in, cancel, execute, live, live_in, made, next, out_of_order, reason, release,
        served, standing, start,
    };
    use crate::server::tests::{Served, register_repository};
    use crate::{Clock, Task};

    pub async fn declare(
        coordinator: &Arc<Coordinator>,
        worker: i64,
        task_id: i64,
        change: &str,
        add: impl FnOnce(&mut DeclareRequest),
    ) -> Result<ChangeValues, WorkerCallError> {
        let mut request = DeclareRequest {
            task_id,
            change: change.into(),
            touches_interface: true,
            ..Default::default()
        };
        add(&mut request);
        let declaration = request.try_into().unwrap();
        let declared = coordinator.declare(worker, declaration).await;
        declared.map(|change| change.values)
    }

    pub fn planned(key: &str, level: worker::RiskLevel) -> PlannedChange {
        PlannedChange {
            key: key.into(),
            values: Some(Values {
                risk_level: level.into(),
                ..Default::default()
            }),
        }
    }

    pub fn plan(task_id: i64, attachment: i64, changes: Vec<PlannedChange>) -> NewMove {
        let request = PlanRequest {
            task_id,
            plan_attachment_id: attachment,
            changes,
        };
        request.try_into().unwrap()
    }

    struct Held {
        served: Served,
        ada: i64,
        task: i64,
        plan: i64,
    }

    async fn holding_a_pull_request_task(clock: Clock) -> Held {
        let served = served(clock).await;
        let coordinator = &served.coordinator;
        register_repository(coordinator, "brig").await;
        let kind = TaskKind::PullRequest;
        let task = add_in(coordinator, "brig", kind, Priority::Normal).await;
        let ada = live_in(coordinator, "ada", "brig").await;
        assert_eq!(start(coordinator, ada).await, task);
        let plan = attach(coordinator, ada, task, AttachmentLabel::Plan, "- How").await;
        let plan = plan.unwrap();
        Held {
            served,
            ada,
            task,
            plan,
        }
    }

    impl Held {
        async fn hand_in_the_plan(&self) {
            let changes = vec![
                planned("schema", worker::RiskLevel::Low),
                planned("api", worker::RiskLevel::Medium),
            ];
            let made = plan(self.task, self.plan, changes);
            let accepted = self.served.coordinator.make_move(self.ada, made);
            accepted.await.unwrap();
        }

        async fn declare(
            &self,
            change: &str,
            add: impl FnOnce(&mut DeclareRequest),
        ) -> Result<ChangeValues, WorkerCallError> {
            let coordinator = &self.served.coordinator;
            declare(coordinator, self.ada, self.task, change, add).await
        }

        async fn shown(&self) -> Task {
            let task = self.served.coordinator.task(TaskId(self.task));
            task.await.unwrap()
        }

        async fn declarations(&self) -> Vec<(String, String, i64)> {
            let sql = "SELECT change_key, added, accepted_at_ms FROM declarations ORDER BY id";
            let pool = self.served.coordinator.store.pool();
            sqlx::query_as(sql).fetch_all(pool).await.unwrap()
        }
    }

    fn keys(task: &Task) -> Vec<&str> {
        task.changes.iter().map(|change| &*change.key).collect()
    }

    #[tokio::test]
    async fn an_accepted_plan_puts_a_pull_request_task_at_implement_on_its_lowest_change() {
        let (_time, clock) = Clock::set_at(Timestamp::constant(5, 0));
        let held = holding_a_pull_request_task(clock).await;
        let (coordinator, ada, task) = (&held.served.coordinator, held.ada, held.task);
        let report = attach(coordinator, ada, task, AttachmentLabel::Report, "- What").await;
        let refused = coordinator.make_move(ada, made(Move::Report, task, report.unwrap()));
        let expected = (RefusalReason::MoveOutOfOrder, vec![worker::Move::Plan]);
        assert_eq!(out_of_order(refused.await), expected);
        assert_eq!(keys(&held.shown().await), [""; 0]);

        for _ in 0..2 {
            held.hand_in_the_plan().await;
        }
        let expected = (TaskState::Claimed, Some(Stage::Implement));
        assert_eq!(standing(coordinator, task).await, expected);
        let shown = held.shown().await;
        assert_eq!(keys(&shown), ["schema", "api"]);
        assert_eq!(shown.risk_level(), Some(RiskLevel::Medium));
        let claim = shown.summary.claim.unwrap();
        assert_eq!(claim.progress.change.unwrap().as_str(), "schema");
        let kept: Vec<(i64, String)> =
            sqlx::query_as("SELECT accepted_at_ms, planned_changes FROM moves")
                .fetch_all(coordinator.store.pool())
                .await
                .unwrap();
        assert_eq!(kept.len(), 1);
        assert_eq!(kept[0].0, 5_000);
        assert!(kept[0].1.contains("\"schema\""), "{}", kept[0].1);

        let one = vec![planned("schema", worker::RiskLevel::Low)];
        for changes in [one, vec![]] {
            let refused = coordinator.make_move(ada, plan(task, held.plan, changes));
            let accepted_next = vec![worker::Move::Implement, worker::Move::Plan];
            let expected = (RefusalReason::AttachmentUsed, accepted_next);
            assert_eq!(out_of_order(refused.await), expected);
        }
        assert_eq!(keys(&held.shown().await), ["schema", "api"]);
    }

    #[tokio::test]
    async fn only_the_plan_of_a_pull_request_task_lists_changes() {
        let held = holding_a_pull_request_task(Clock::system()).await;
        let (coordinator, ada) = (&held.served.coordinator, held.ada);
        let refused = coordinator.make_move(ada, plan(held.task, held.plan, vec![]));
        assert_eq!(reason(refused.await), RefusalReason::NoChanges);

        let task = add(coordinator, "web", Priority::Normal, &[]).await;
        let grace = live(coordinator, "grace").await;
        assert_eq!(start(coordinator, grace).await, task);
        let attachment = attach(coordinator, grace, task, AttachmentLabel::Plan, "- How").await;
        let changes = vec![planned("api", worker::RiskLevel::High)];
        let refused = coordinator.make_move(grace, plan(task, attachment.unwrap(), changes));
        assert_eq!(reason(refused.await), RefusalReason::ChangesNotTaken);
        let refused = declare(coordinator, grace, task, "api", |_| ()).await;
        assert_eq!(reason(refused), RefusalReason::NoSuchChange);
        for task in [held.task, task] {
            let expected = (TaskState::Claimed, Some(Stage::Plan));
            assert_eq!(standing(coordinator, task).await, expected);
        }
    }

    #[tokio::test]
    async fn a_change_below_the_minimum_risk_level_is_refused_by_its_key() {
        let held = holding_a_pull_request_task(Clock::system()).await;
        let (coordinator, ada) = (&held.served.coordinator, held.ada);
        execute(coordinator, "UPDATE tasks SET minimum_risk = 'medium'").await;
        let changes = |level| {
            let changes = vec![
                planned("schema", worker::RiskLevel::High),
                planned("api", level),
            ];
            plan(held.task, held.plan, changes)
        };
        let refused = coordinator.make_move(ada, changes(worker::RiskLevel::Low));
        match refused.await.unwrap_err() {
            WorkerCallError::Refused { refusal, .. } => {
                assert_eq!(refusal.reason(), RefusalReason::RiskBelowMinimum);
                assert_eq!(refusal.change(), "api");
                let accepted_next: Vec<_> = refusal.accepted_next().collect();
                assert_eq!(accepted_next, [worker::Move::Plan]);
            }
            error => panic!("{error:?}"),
        }
        let accepted = coordinator.make_move(ada, changes(worker::RiskLevel::Medium));
        accepted.await.unwrap();
    }

    #[tokio::test]
    async fn a_declaration_adds_to_one_change_and_is_kept_with_its_time() {
        let (time, clock) = Clock::set_at(Timestamp::constant(1, 0));
        let held = holding_a_pull_request_task(clock).await;
        let refused = held.declare("api", |_| ()).await.map(|_| ());
        let expected = (RefusalReason::NoSuchChange, vec![worker::Move::Plan]);
        assert_eq!(out_of_order(refused), expected);
        held.hand_in_the_plan().await;
        let refused = held.declare("web", |_| ()).await;
        assert_eq!(reason(refused), RefusalReason::NoSuchChange);

        time.set(Timestamp::constant(2, 0));
        let lowered = held.declare("api", |request| request.risk_level = Some(1));
        assert_eq!(reason(lowered.await), RefusalReason::RiskLowered);
        let raise = |request: &mut DeclareRequest| request.risk_level = Some(3);
        for second in [3, 4] {
            time.set(Timestamp::constant(second, 0));
            let values = held.declare("api", raise).await.unwrap();
            assert_eq!(values.risk_level, RiskLevel::High);
            assert!(values.touches_interface);
        }
        let call = |request: &mut DeclareRequest| {
            request.judgement_call = Some(worker::JudgementCall {
                kind: worker::JudgementCallKind::Design.into(),
                chosen: "Two tables".into(),
                rejected: "One".into(),
            });
        };
        held.declare("api", call).await.unwrap();
        held.declare("schema", call).await.unwrap();

        let kept = held.declarations().await;
        let kept: Vec<_> = kept.iter().map(|(key, _, at)| (&**key, *at)).collect();
        assert_eq!(kept, [("api", 3_000), ("api", 4_000), ("schema", 4_000)]);
        let shown = held.shown().await;
        assert_eq!(shown.risk_level(), Some(RiskLevel::High));
        let [schema, api] = &shown.changes[..] else {
            panic!("{:?}", shown.changes);
        };
        assert_eq!(schema.values.risk_level, RiskLevel::Low);
        for change in [schema, api] {
            let [JudgementCall { chosen, .. }] = &change.values.judgement_calls[..] else {
                panic!("{change:?}");
            };
            assert_eq!(chosen, "Two tables");
        }
        held.hand_in_the_plan().await;
        assert_eq!(held.shown().await.changes, shown.changes);
    }

    #[tokio::test]
    async fn a_declaration_that_changes_nothing_is_answered_and_not_kept() {
        let held = holding_a_pull_request_task(Clock::system()).await;
        held.hand_in_the_plan().await;
        let area = |request: &mut DeclareRequest| {
            request.custom_sensitive_areas = vec!["tax-rules".into()];
        };
        let raise = |request: &mut DeclareRequest| {
            request.risk_level = Some(worker::RiskLevel::High.into());
        };
        held.declare("api", area).await.unwrap();
        let values = held.declare("api", raise).await.unwrap();
        let kept = held.declarations().await;
        assert_eq!(kept.len(), 2);
        for _ in 0..3 {
            assert_eq!(held.declare("api", area).await.unwrap(), values);
            assert_eq!(held.declare("api", raise).await.unwrap(), values);
        }
        assert_eq!(held.declarations().await, kept);
    }

    #[tokio::test]
    async fn a_release_takes_the_changes_away_and_a_cancel_does_not() {
        let held = holding_a_pull_request_task(Clock::system()).await;
        let (coordinator, ada, task) = (&held.served.coordinator, held.ada, held.task);
        held.hand_in_the_plan().await;
        held.declare("api", |_| ()).await.unwrap();
        release(coordinator, task).await.unwrap();
        assert_eq!(keys(&held.shown().await), [""; 0]);

        assert_eq!(next(coordinator, ada).await, Some((task, true)));
        let refused = held.declare("api", |_| ()).await;
        assert_eq!(reason(refused), RefusalReason::StartNotConfirmed);
        let started = coordinator.confirm_start(ada, TaskId(task)).await;
        started.unwrap();
        let refused = held.declare("api", |_| ()).await;
        assert_eq!(reason(refused), RefusalReason::NoSuchChange);
        assert_eq!(keys(&held.shown().await), [""; 0]);
        let attachment = attach(coordinator, ada, task, AttachmentLabel::Plan, "- Now").await;
        let changes = vec![planned("api", worker::RiskLevel::Low)];
        let made = plan(task, attachment.unwrap(), changes);
        coordinator.make_move(ada, made).await.unwrap();
        cancel(coordinator, task).await.unwrap();
        let shown = held.shown().await;
        assert_eq!(keys(&shown), ["api"]);
        assert_eq!(shown.risk_level(), Some(RiskLevel::Low));
        assert_eq!(held.declarations().await.len(), 1);
    }

    #[tokio::test]
    async fn an_attachment_is_about_one_change_or_the_whole_task() {
        let held = holding_a_pull_request_task(Clock::system()).await;
        let (coordinator, ada) = (&held.served.coordinator, held.ada);
        let add = async |change: Option<&str>| {
            let request = AddAttachmentRequest {
                task_id: held.task,
                label: worker::AttachmentLabel::Report.into(),
                text: "- Same".into(),
                change: change.map(Into::into),
            };
            let attachment = NewAttachment::checked(request, 100).unwrap();
            coordinator.add_attachment(ada, attachment).await
        };
        let refused = add(Some("api")).await;
        assert_eq!(reason(refused), RefusalReason::NoSuchChange);
        held.hand_in_the_plan().await;
        let mut ids = Vec::new();
        for _ in 0..2 {
            for change in [None, Some("schema"), Some("api")] {
                ids.push(add(change).await.unwrap().0);
            }
        }
        assert_eq!(ids, [2, 3, 4, 2, 3, 4]);
        let refused = add(Some("web")).await;
        assert_eq!(reason(refused), RefusalReason::NoSuchChange);
        let shown = held.shown().await.attachments;
        let about: Vec<_> = shown.iter().map(|each| each.change.as_deref()).collect();
        assert_eq!(about, [None, None, Some("schema"), Some("api")]);
    }
}
