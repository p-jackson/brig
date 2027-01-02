use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use brig_domain::{
    AttachmentId, AttachmentLabel, Examination, NewAttachment, NewGuidance, Outcome, TaskId,
};

use crate::claims::WorkerCallError;
use crate::{ChangeError, Coordinator, Door, ReadError, Update};

/// A text document on a Task, without its text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Attachment {
    /// The id.
    pub id: AttachmentId,
    /// The Task it is on.
    pub task: TaskId,
    /// What kind of document it is.
    pub label: AttachmentLabel,
    /// The name of the Worker that wrote it. None when the host side did.
    pub worker: Option<String>,
    /// The key of the Change it is about. None when it is about the whole Task.
    pub change: Option<String>,
}

/// A checks or Self-review Move that an Attachment was handed in with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HandedInResult {
    /// The number of the round.
    pub round: u32,
    /// What the Move said came of everything that this Attachment is about, which is more than one
    /// review when their reviewers wrote the same text.
    pub outcomes: BTreeMap<Examination, Outcome>,
    /// Those of them that no later round of the same Change replaced. Empty when the Move was made
    /// under an earlier Claim, or under one that was released.
    pub latest: BTreeSet<Examination>,
}

/// The Move that an Attachment was handed in with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HandedIn {
    /// The key of the Change that the Move was about. None when it was about the whole Task.
    pub change: Option<String>,
    /// Whether it was made under the latest Claim on the Task, while that is not released.
    pub is_under_latest_claim: bool,
    /// The result, for a checks or a Self-review Move.
    pub result: Option<HandedInResult>,
}

impl Coordinator {
    /// One Attachment with its text, which is not to be trusted when a Worker wrote it.
    pub async fn attachment(&self, id: AttachmentId) -> Result<(Attachment, String), ReadError> {
        self.store.attachment(id).await
    }

    /// How the text of each Attachment on a Task begins, for telling them apart without reading
    /// every one in full. With `after`, only of those added after that one. The words of a Worker
    /// are not to be trusted here either.
    pub async fn openings_of_attachments(
        &self,
        task: TaskId,
        after: Option<AttachmentId>,
    ) -> Result<BTreeMap<AttachmentId, String>, ReadError> {
        self.store.openings_of_attachments(task, after).await
    }

    /// The Move that each Attachment on a Task was handed in with, for those that a Move named.
    pub async fn moves_of_attachments(
        &self,
        task: TaskId,
    ) -> Result<BTreeMap<AttachmentId, HandedIn>, ReadError> {
        self.store.moves_of_attachments(task).await
    }

    /// Adds guidance to a Task that has not ended, and records it. A Worker that waits on the Task
    /// hears of it at once. Once begun this runs to its end, also when the caller stops waiting for
    /// it.
    pub async fn add_guidance(
        self: &Arc<Self>,
        guidance: &NewGuidance,
        door: Door,
    ) -> Result<AttachmentId, ChangeError> {
        let guidance = guidance.clone();
        self.to_its_end(move |coordinator| async move {
            let silence = coordinator.silence();
            let added = coordinator.store.add_guidance(&guidance, &silence, door);
            let id = added.await?;
            coordinator.let_waits_look_again();
            coordinator.tell(Update::Task(guidance.task));
            Ok(id)
        })
        .await
    }

    pub(crate) async fn add_attachment(
        self: &Arc<Self>,
        worker: i64,
        attachment: NewAttachment,
    ) -> Result<AttachmentId, WorkerCallError> {
        self.to_its_end(move |coordinator| async move {
            let most = coordinator.config.attachments_per_claim;
            let at = coordinator.clock.now();
            let added = coordinator
                .store
                .add_attachment(worker, &attachment, most, at);
            let (id, is_new) = coordinator.answer(worker, added).await?;
            if is_new {
                coordinator.tell(Update::Task(attachment.task));
            }
            Ok(id)
        })
        .await
    }

    pub(crate) async fn attachment_for_worker(
        &self,
        worker: i64,
        id: AttachmentId,
    ) -> Result<(Attachment, String), WorkerCallError> {
        let at = self.clock.now();
        self.answer(worker, self.store.attachment_for_worker(worker, id, at))
            .await
    }
}

#[cfg(test)]
pub mod tests {
    use brig_domain::{Move, TaskState};
    use brig_proto::host::{AddGuidanceRequest, Priority};
    use brig_proto::worker::{self, AddAttachmentRequest, RefusalReason};

    use super::*;
    use crate::claims::tests::{
        add, cancel, execute, hand_in_a_report, live, made, reason, release, served, served_as,
        start,
    };
    use crate::{Clock, Config};

    pub async fn attach(
        coordinator: &Arc<Coordinator>,
        worker: i64,
        task_id: i64,
        label: AttachmentLabel,
        text: &str,
    ) -> Result<i64, WorkerCallError> {
        let request = AddAttachmentRequest {
            task_id,
            label: worker::AttachmentLabel::from(label).into(),
            text: text.into(),
            change: None,
        };
        let checked = NewAttachment::checked(request, coordinator.config.attachment_bytes);
        let added = coordinator.add_attachment(worker, checked.unwrap()).await;
        added.map(|id| id.0)
    }

    pub async fn guide(
        coordinator: &Arc<Coordinator>,
        id: i64,
        text: &str,
    ) -> Result<i64, ChangeError> {
        let text = text.into();
        let request = AddGuidanceRequest { id, text };
        let checked = NewGuidance::checked(request, coordinator.config.attachment_bytes).unwrap();
        let added = coordinator.add_guidance(&checked, Door::Socket);
        added.await.map(|id| id.0)
    }

    async fn listed(coordinator: &Coordinator, worker: i64, task: i64) -> Vec<i64> {
        let read = coordinator.task_in_held_project(worker, TaskId(task)).await;
        let attachments = read.unwrap().0.attachments.into_iter();
        attachments.map(|attachment| attachment.id.0).collect()
    }

    async fn read(
        coordinator: &Arc<Coordinator>,
        worker: i64,
        id: i64,
    ) -> Result<(Attachment, String), WorkerCallError> {
        let id = AttachmentId(id);
        coordinator.attachment_for_worker(worker, id).await
    }

    #[tokio::test]
    async fn the_same_text_with_the_same_label_is_added_once_and_does_not_use_up_the_cap() {
        use AttachmentLabel::{Plan, Report};
        let config = Config {
            attachments_per_claim: 2,
            ..Config::default()
        };
        let served = served_as(Clock::system(), config).await;
        let coordinator = &served.coordinator;
        let task = add(coordinator, "web", Priority::Normal, &[]).await;
        let ada = live(coordinator, "ada").await;
        start(coordinator, ada).await;
        let attach = |label, text| attach(coordinator, ada, task, label, text);
        let first = attach(Plan, "- One").await.unwrap();
        assert_eq!(attach(Plan, "- One").await.unwrap(), first);
        let second = attach(Report, "- One").await.unwrap();
        assert_ne!(second, first);
        for (label, text) in [(Plan, "- Two"), (Plan, "- One\n"), (Report, "- Two")] {
            let refused = attach(label, text).await;
            assert_eq!(reason(refused), RefusalReason::TooManyAttachments);
        }
        assert_eq!(attach(Plan, "- One").await.unwrap(), first);
        assert_eq!(attach(Report, "- One").await.unwrap(), second);

        release(coordinator, task).await.unwrap();
        assert_eq!(start(coordinator, ada).await, task);
        let under_the_new_claim = attach(Plan, "- One").await.unwrap();
        assert_ne!(under_the_new_claim, first);
        let kept = coordinator.task(TaskId(task)).await.unwrap().attachments;
        let kept: Vec<_> = kept.iter().map(|attachment| attachment.id.0).collect();
        assert_eq!(kept, [first, second, under_the_new_claim]);
    }

    #[tokio::test]
    async fn how_each_attachment_begins_is_read_without_the_rest() {
        let served = served(Clock::system()).await;
        let coordinator = &served.coordinator;
        let task = add(coordinator, "web", Priority::Normal, &[]).await;
        let other = add(coordinator, "web", Priority::Normal, &[]).await;
        guide(coordinator, other, "- Elsewhere").await.unwrap();
        let first = guide(coordinator, task, "- One\n- Two").await.unwrap();
        let long = "é".repeat(2_000);
        let second = guide(coordinator, task, &long).await.unwrap();
        let first = (AttachmentId(first), "- One\n- Two".to_owned());
        let second = (AttachmentId(second), "é".repeat(1_024));
        let openings = async |task, after| {
            let read = coordinator.openings_of_attachments(TaskId(task), after);
            read.await.unwrap().into_iter().collect::<Vec<_>>()
        };
        let after = Some(first.0);
        let all = openings(task, None).await;
        assert_eq!(all, [first, second]);
        assert_eq!(openings(task, after).await, all[1..]);
        assert_eq!(openings(99, None).await, []);
    }

    #[tokio::test]
    async fn an_attachment_is_added_only_to_the_task_that_is_held() {
        let served = served(Clock::system()).await;
        let coordinator = &served.coordinator;
        let held = add(coordinator, "web", Priority::High, &[]).await;
        let other = add(coordinator, "web", Priority::Normal, &[]).await;
        let ada = live(coordinator, "ada").await;
        let label = AttachmentLabel::Plan;
        let refused = attach(coordinator, ada, held, label, "x").await;
        assert_eq!(reason(refused), RefusalReason::NoTaskHeld);
        assert_eq!(start(coordinator, ada).await, held);
        for task in [other, 99, 0, -1] {
            let refused = attach(coordinator, ada, task, label, "x").await;
            assert_eq!(reason(refused), RefusalReason::NotAllowed);
        }
    }

    #[tokio::test]
    async fn a_worker_reads_attachments_of_its_task_and_its_direct_dependencies_only() {
        let served = served(Clock::system()).await;
        let coordinator = &served.coordinator;
        let elsewhere = add(coordinator, "api", Priority::High, &[]).await;
        let indirect = add(coordinator, "web", Priority::Normal, &[]).await;
        let direct = add(coordinator, "web", Priority::Normal, &[indirect]).await;
        let held = add(coordinator, "web", Priority::Normal, &[direct]).await;
        let ada = live(coordinator, "ada").await;
        let mut written = Vec::new();
        for task in [elsewhere, indirect, direct] {
            assert_eq!(start(coordinator, ada).await, task);
            written.push(hand_in_a_report(coordinator, ada, task).await);
        }
        let refused = read(coordinator, ada, written[2][1]).await;
        assert_eq!(reason(refused), RefusalReason::NoTaskHeld);

        assert_eq!(start(coordinator, ada).await, held);
        let label = AttachmentLabel::Plan;
        let earlier = attach(coordinator, ada, held, label, "Of ada").await;
        let earlier = earlier.unwrap();
        release(coordinator, held).await.unwrap();
        let grace = live(coordinator, "grace").await;
        assert_eq!(start(coordinator, grace).await, held);
        let own = attach(coordinator, grace, held, label, "Of grace").await;
        let own = own.unwrap();

        for (id, task, label, worker, text) in [
            (written[2][0], direct, label, "ada", "- It is so"),
            (
                written[2][1],
                direct,
                AttachmentLabel::Report,
                "ada",
                "- It is so",
            ),
            (earlier, held, label, "ada", "Of ada"),
            (own, held, label, "grace", "Of grace"),
        ] {
            let expected = Attachment {
                id: AttachmentId(id),
                task: TaskId(task),
                label,
                worker: Some(worker.into()),
                change: None,
            };
            let found = read(coordinator, grace, id).await.unwrap();
            assert_eq!(found, (expected, text.to_owned()));
        }
        let [of_elsewhere, of_indirect] = [written[0], written[1]];
        for id in [of_elsewhere, of_indirect, [99, 0]].concat() {
            let refused = read(coordinator, grace, id).await;
            assert_eq!(reason(refused), RefusalReason::NotAllowed);
        }

        for (task, listed) in [
            (held, vec![earlier, own]),
            (direct, written[2].to_vec()),
            (indirect, vec![]),
        ] {
            let read = coordinator.task_in_held_project(grace, TaskId(task));
            let (task, _) = read.await.unwrap();
            let found = task.attachments.iter().map(|attachment| attachment.id.0);
            assert_eq!(found.collect::<Vec<_>>(), listed);
        }
    }

    #[tokio::test]
    async fn guidance_is_kept_for_every_claim_and_changes_nothing_else() {
        let config = Config {
            attachments_per_claim: 1,
            ..Config::default()
        };
        let served = served_as(Clock::system(), config).await;
        let coordinator = &served.coordinator;
        let blocking = add(coordinator, "web", Priority::Normal, &[]).await;
        let task = add(coordinator, "web", Priority::Normal, &[blocking]).await;
        let before = coordinator.task(TaskId(task)).await.unwrap();
        let first = guide(coordinator, task, "- Same").await.unwrap();
        let second = guide(coordinator, task, "- Same").await.unwrap();
        assert_ne!(first, second);
        let mut after = coordinator.task(TaskId(task)).await.unwrap();
        let guidance = |id| Attachment {
            id: AttachmentId(id),
            task: TaskId(task),
            label: AttachmentLabel::Guidance,
            worker: None,
            change: None,
        };
        assert_eq!(after.attachments, [guidance(first), guidance(second)]);
        after.attachments.clear();
        assert_eq!(after, before);

        execute(
            coordinator,
            "UPDATE tasks SET completed_at_ms = 1 WHERE id = 1",
        )
        .await;
        for name in ["grace", "edith"] {
            let worker = live(coordinator, name).await;
            assert_eq!(start(coordinator, worker).await, task);
            assert_eq!(
                listed(coordinator, worker, task).await[..2],
                [first, second]
            );
            let expected = (guidance(first), "- Same".to_owned());
            assert_eq!(read(coordinator, worker, first).await.unwrap(), expected);
            let plan = AttachmentLabel::Plan;
            attach(coordinator, worker, task, plan, "How")
                .await
                .unwrap();
            let refused = attach(coordinator, worker, task, plan, "More").await;
            assert_eq!(reason(refused), RefusalReason::TooManyAttachments);
            let refused = coordinator.make_move(worker, made(Move::Plan, task, first));
            let expected = RefusalReason::AttachmentOfAnotherClaim;
            assert_eq!(reason(refused.await), expected);
            release(coordinator, task).await.unwrap();
        }
    }

    #[tokio::test]
    async fn guidance_is_refused_once_the_task_has_ended() {
        let served = served(Clock::system()).await;
        let coordinator = &served.coordinator;
        let complete = add(coordinator, "web", Priority::High, &[]).await;
        let cancelled = add(coordinator, "web", Priority::Normal, &[]).await;
        let ada = live(coordinator, "ada").await;
        start(coordinator, ada).await;
        guide(coordinator, complete, "While claimed").await.unwrap();
        hand_in_a_report(coordinator, ada, complete).await;
        cancel(coordinator, cancelled).await.unwrap();
        for (id, expected) in [
            (complete, TaskState::Complete),
            (cancelled, TaskState::Cancelled),
        ] {
            let before = coordinator.task(TaskId(id)).await.unwrap();
            match guide(coordinator, id, "Too late").await.unwrap_err() {
                ChangeError::TaskEnded { task, state } => {
                    assert_eq!((task.0, state), (id, expected));
                }
                error => panic!("{error:?}"),
            }
            assert_eq!(coordinator.task(TaskId(id)).await.unwrap(), before);
        }
        let unknown = guide(coordinator, 99, "Nobody").await.unwrap_err();
        assert!(matches!(unknown, ChangeError::Unknown(_)), "{unknown:?}");
    }

    #[tokio::test]
    async fn a_worker_reads_guidance_on_every_task_of_its_project_and_no_other() {
        let served = served(Clock::system()).await;
        let coordinator = &served.coordinator;
        let unrelated = add(coordinator, "web", Priority::High, &[]).await;
        let held = add(coordinator, "web", Priority::Normal, &[]).await;
        let elsewhere = add(coordinator, "api", Priority::Low, &[]).await;
        let of_unrelated = guide(coordinator, unrelated, "- Here").await.unwrap();
        let of_elsewhere = guide(coordinator, elsewhere, "- There").await.unwrap();
        let grace = live(coordinator, "grace").await;
        start(coordinator, grace).await;
        let plan = AttachmentLabel::Plan;
        let of_grace = attach(coordinator, grace, unrelated, plan, "How").await;
        let ada = live(coordinator, "ada").await;
        let refused = read(coordinator, ada, of_unrelated).await;
        assert_eq!(reason(refused), RefusalReason::NoTaskHeld);
        assert_eq!(start(coordinator, ada).await, held);

        let (attachment, text) = read(coordinator, ada, of_unrelated).await.unwrap();
        assert_eq!((attachment.worker, &*text), (None, "- Here"));
        assert_eq!(listed(coordinator, ada, unrelated).await, [of_unrelated]);
        for id in [of_elsewhere, of_grace.unwrap()] {
            let refused = read(coordinator, ada, id).await;
            assert_eq!(reason(refused), RefusalReason::NotAllowed);
        }
    }
}
