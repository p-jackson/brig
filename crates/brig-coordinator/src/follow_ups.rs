use std::sync::Arc;

use brig_domain::{AttachmentId, FollowUpFilter, TaskId};

use crate::{ChangeError, Coordinator, Door, ReadError, Update};

/// Further work a Worker noticed, without its text, and the mark beside it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FollowUp {
    /// The id of the Attachment it is.
    pub id: AttachmentId,
    /// The Task it is on.
    pub task: TaskId,
    /// The name of the Worker that wrote it.
    pub worker: String,
    /// Whether it is marked as dealt with.
    pub is_dealt_with: bool,
    /// The Task that came of it, when one did.
    pub became: Option<TaskId>,
    /// How many bytes its text holds.
    pub bytes: u64,
}

impl Coordinator {
    /// The Follow-ups a filter leaves, oldest first.
    pub async fn follow_ups(&self, filter: &FollowUpFilter) -> Result<Vec<FollowUp>, ReadError> {
        self.store.follow_ups(filter).await
    }

    /// Marks a Follow-up as dealt with, or takes the mark away with the Task it names, and records
    /// it. One that stands so already is left as it is, and nothing is recorded. Once begun this runs
    /// to its end, also when the caller stops waiting for it.
    pub async fn mark_follow_up(
        self: &Arc<Self>,
        id: AttachmentId,
        is_dealt_with: bool,
        door: Door,
    ) -> Result<(), ChangeError> {
        self.to_its_end(move |coordinator| async move {
            let at = coordinator.clock.now();
            let store = &coordinator.store;
            let marked = store.mark_follow_up(id, is_dealt_with, at, door);
            if let Some(task) = marked.await? {
                coordinator.tell(Update::Task(task));
            }
            Ok(())
        })
        .await
    }
}

#[cfg(test)]
mod tests {
    use brig_domain::{AttachmentLabel, HistoryFilter};
    use brig_proto::host::host_service_client::HostServiceClient;
    use brig_proto::host::{
        self, AddTasksRequest, ListFollowUpsRequest, MarkFollowUpRequest, Priority,
    };
    use brig_proto::send_protocol_version;
    use brig_proto::worker::RefusalReason;
    use tonic::Code;

    use super::*;
    use crate::attachments::tests::attach;
    use crate::claims::tests::{add, hand_in_a_report, live, next, reason, release, served, start};
    use crate::server::tests::Served;
    use crate::{Change, Clock};

    async fn listed(coordinator: &Coordinator, includes_dealt_with: bool) -> Vec<FollowUp> {
        let filter = FollowUpFilter {
            project: None,
            includes_dealt_with,
        };
        coordinator.follow_ups(&filter).await.unwrap()
    }

    async fn recorded(coordinator: &Coordinator) -> Vec<(Door, Change)> {
        let history = coordinator.history(&HistoryFilter::default()).await;
        let changes = history.unwrap().into_iter();
        changes
            .filter(|entry| {
                matches!(
                    entry.change,
                    Change::FollowUpMarked { .. } | Change::FollowUpUnmarked { .. }
                )
            })
            .map(|entry| (entry.door, entry.change))
            .collect()
    }

    fn follow_up(id: i64, task: i64, worker: &str) -> FollowUp {
        FollowUp {
            id: AttachmentId(id),
            task: TaskId(task),
            worker: worker.into(),
            is_dealt_with: false,
            became: None,
            bytes: 5,
        }
    }

    #[tokio::test]
    async fn a_follow_up_is_taken_while_the_task_is_held_and_needs_no_move() {
        let served = served(Clock::system()).await;
        let coordinator = &served.coordinator;
        let task = add(coordinator, "web", Priority::Normal, &[]).await;
        let ada = live(coordinator, "ada").await;
        let hand_in = |text| attach(coordinator, ada, task, AttachmentLabel::FollowUp, text);
        assert_eq!(next(coordinator, ada).await, Some((task, true)));
        let before_the_start = hand_in("- One").await.unwrap();
        assert_eq!(start(coordinator, ada).await, task);
        let in_the_plan_stage = hand_in("- Two").await.unwrap();
        assert_eq!(hand_in("- One").await.unwrap(), before_the_start);
        hand_in_a_report(coordinator, ada, task).await;
        assert_eq!(reason(hand_in("- Three").await), RefusalReason::NoTaskHeld);
        assert_eq!(
            listed(coordinator, false).await,
            [before_the_start, in_the_plan_stage].map(|id| follow_up(id, task, "ada"))
        );
    }

    #[tokio::test]
    async fn the_list_is_of_follow_ups_only_across_tasks_and_workers() {
        let served = served(Clock::system()).await;
        let coordinator = &served.coordinator;
        let of_web = add(coordinator, "web", Priority::High, &[]).await;
        let of_api = add(coordinator, "api", Priority::Normal, &[]).await;
        let ada = live(coordinator, "ada").await;
        let grace = live(coordinator, "grace").await;
        let label = AttachmentLabel::FollowUp;
        assert_eq!(start(coordinator, ada).await, of_web);
        assert_eq!(start(coordinator, grace).await, of_api);
        let plan = attach(coordinator, ada, of_web, AttachmentLabel::Plan, "- One").await;
        plan.unwrap();
        let of_ada = attach(coordinator, ada, of_web, label, "- One").await;
        let of_ada = follow_up(of_ada.unwrap(), of_web, "ada");
        let of_grace = attach(coordinator, grace, of_api, label, "- One").await;
        let of_grace = follow_up(of_grace.unwrap(), of_api, "grace");
        release(coordinator, of_web).await.unwrap();
        assert_eq!(
            listed(coordinator, false).await,
            [of_ada.clone(), of_grace.clone()]
        );
        for (project, expected) in [("web", of_ada), ("api", of_grace)] {
            let filter = FollowUpFilter {
                project: Some(project.parse().unwrap()),
                includes_dealt_with: true,
            };
            let found = coordinator.follow_ups(&filter).await.unwrap();
            assert_eq!(found, [expected]);
        }
    }

    #[tokio::test]
    async fn a_mark_is_set_and_cleared_and_each_change_of_it_is_recorded_once() {
        let served = served(Clock::system()).await;
        let coordinator = &served.coordinator;
        let task = add(coordinator, "web", Priority::Normal, &[]).await;
        let ada = live(coordinator, "ada").await;
        start(coordinator, ada).await;
        let label = AttachmentLabel::FollowUp;
        let id = attach(coordinator, ada, task, label, "- One").await;
        let id = id.unwrap();
        let read = coordinator.attachment(AttachmentId(id)).await.unwrap();
        let open = follow_up(id, task, "ada");
        let dealt_with = FollowUp {
            is_dealt_with: true,
            ..open.clone()
        };
        let marked = Change::FollowUpMarked {
            follow_up_id: id,
            task_id: task,
            became_task_id: None,
        };
        let unmarked = Change::FollowUpUnmarked {
            follow_up_id: id,
            task_id: task,
        };
        for (is_dealt_with, door, left, all, count) in [
            (false, Door::Socket, vec![open.clone()], open.clone(), 0),
            (true, Door::Board, vec![], dealt_with.clone(), 1),
            (true, Door::Socket, vec![], dealt_with, 1),
            (false, Door::Socket, vec![open.clone()], open.clone(), 2),
        ] {
            let marking = coordinator.mark_follow_up(AttachmentId(id), is_dealt_with, door);
            marking.await.unwrap();
            assert_eq!(listed(coordinator, false).await, left);
            assert_eq!(listed(coordinator, true).await, [all]);
            assert_eq!(recorded(coordinator).await.len(), count);
        }
        assert_eq!(
            recorded(coordinator).await,
            [(Door::Board, marked), (Door::Socket, unmarked)]
        );
        let read_again = coordinator.attachment(AttachmentId(id)).await.unwrap();
        assert_eq!(read_again, read);
    }

    fn task_from(key: &str, follow_up: Option<i64>) -> host::NewTask {
        host::NewTask {
            key: Some(key.into()),
            project: "api".into(),
            kind: host::TaskKind::Report.into(),
            title: "Look".into(),
            ticket: Some("ENG-1".into()),
            follow_up,
            ..Default::default()
        }
    }

    async fn served_with_a_plan_and_two_follow_ups() -> (Served, [i64; 3]) {
        let served = served(Clock::system()).await;
        let coordinator = &served.coordinator;
        let task = add(coordinator, "web", Priority::Normal, &[]).await;
        assert_eq!(task, 1);
        let ada = live(coordinator, "ada").await;
        start(coordinator, ada).await;
        let mut ids = [0; 3];
        let texts = [
            (AttachmentLabel::Plan, "- How"),
            (AttachmentLabel::FollowUp, "- One"),
            (AttachmentLabel::FollowUp, "- Two"),
        ];
        for ((label, text), id) in texts.into_iter().zip(&mut ids) {
            let added = attach(coordinator, ada, task, label, text).await;
            *id = added.unwrap();
        }
        (served, ids)
    }

    #[tokio::test]
    async fn what_is_not_a_follow_up_to_deal_with_is_refused_and_marks_nothing() {
        let (served, [plan, first, second]) = served_with_a_plan_and_two_follow_ups().await;
        let coordinator = &served.coordinator;
        coordinator
            .mark_follow_up(AttachmentId(second), true, Door::Board)
            .await
            .unwrap();
        let channel = served.host_channel().await;
        let mut client = HostServiceClient::with_interceptor(channel, send_protocol_version);

        let unknown_dependency = host::NewTask {
            depends_on: vec![99],
            ..task_from("bad", None)
        };
        for (bad, code, why) in [
            (unknown_dependency, Code::NotFound, "there is no Task 99"),
            (
                task_from("bad", Some(99)),
                Code::NotFound,
                "there is no Attachment 99",
            ),
            (
                task_from("bad", Some(plan)),
                Code::InvalidArgument,
                "Attachment 1 is a plan and not a Follow-up",
            ),
            (
                task_from("bad", Some(second)),
                Code::FailedPrecondition,
                "Follow-up 3 is dealt with already: undo that to add a Task from it",
            ),
            (
                task_from("bad", Some(first)),
                Code::InvalidArgument,
                "`follow_up` names 2, and so does another Task of the call",
            ),
        ] {
            let tasks = vec![task_from("good", Some(first)), bad];
            let refused = client.add_tasks(AddTasksRequest { tasks }).await;
            let refused = refused.unwrap_err();
            let why = format!("Task `bad`: {why}");
            assert_eq!((refused.code(), refused.message()), (code, &*why));
            let left = listed(coordinator, false).await;
            assert_eq!(left, [follow_up(first, 1, "ada")]);
            assert_eq!(recorded(coordinator).await.len(), 1);
        }
        for (id, code) in [(plan, Code::InvalidArgument), (99, Code::NotFound)] {
            for is_dealt_with in [true, false] {
                let request = MarkFollowUpRequest { id, is_dealt_with };
                let refused = client.mark_follow_up(request).await.unwrap_err();
                assert_eq!(refused.code(), code);
            }
        }
        let project = Some("nowhere".into());
        let request = ListFollowUpsRequest {
            project,
            includes_dealt_with: false,
        };
        let refused = client.list_follow_ups(request).await.unwrap_err();
        assert_eq!(refused.code(), Code::NotFound);
    }

    #[tokio::test]
    async fn a_task_from_a_follow_up_marks_it_until_the_mark_is_taken_away() {
        let (served, [_, first, second]) = served_with_a_plan_and_two_follow_ups().await;
        let coordinator = &served.coordinator;
        let channel = served.host_channel().await;
        let mut client = HostServiceClient::with_interceptor(channel, send_protocol_version);
        let tasks = vec![task_from("other", None), task_from("good", Some(first))];
        let added = client.add_tasks(AddTasksRequest { tasks }).await.unwrap();
        let became = added.into_inner().ids[1];
        let all = client.list_follow_ups(ListFollowUpsRequest {
            project: None,
            includes_dealt_with: true,
        });
        let sent = |id, became_task_id: Option<i64>| host::FollowUp {
            id,
            task_id: 1,
            worker: "ada".into(),
            is_dealt_with: became_task_id.is_some(),
            became_task_id,
        };
        assert_eq!(
            all.await.unwrap().into_inner().follow_ups,
            [sent(first, Some(became)), sent(second, None)]
        );
        let marked = Change::FollowUpMarked {
            follow_up_id: first,
            task_id: 1,
            became_task_id: Some(became),
        };
        assert_eq!(recorded(coordinator).await, [(Door::Socket, marked)]);

        for is_dealt_with in [false, true] {
            let id = AttachmentId(first);
            let marking = coordinator.mark_follow_up(id, is_dealt_with, Door::Socket);
            marking.await.unwrap();
        }
        assert_eq!(listed(coordinator, true).await[0].became, None);
    }
}
