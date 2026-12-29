use brig_domain::{AttachmentId, AttachmentLabel, NewAttachment, TaskId};

use crate::claims::WorkerCallError;
use crate::{Coordinator, ReadError};

/// A text document on a Task, without its text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Attachment {
    /// The id.
    pub id: AttachmentId,
    /// The Task it is on.
    pub task: TaskId,
    /// What kind of document it is.
    pub label: AttachmentLabel,
    /// The name of the Worker that wrote it.
    pub worker: String,
}

impl Coordinator {
    /// One Attachment with its text, which is a Worker's own and not to be trusted.
    pub async fn attachment(&self, id: AttachmentId) -> Result<(Attachment, String), ReadError> {
        self.store.attachment(id).await
    }

    pub(crate) async fn add_attachment(
        &self,
        worker: i64,
        attachment: &NewAttachment,
    ) -> Result<AttachmentId, WorkerCallError> {
        let (most, at) = (self.config.attachments_per_claim, self.clock.now());
        let added = self.store.add_attachment(worker, attachment, most, at);
        self.answer(worker, added).await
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
    use brig_proto::host::Priority;
    use brig_proto::worker::{self, AddAttachmentRequest, RefusalReason};

    use super::*;
    use crate::claims::tests::{
        add, execute, hand_in_a_report, live, reason, served, served_as, start,
    };
    use crate::{Clock, Config};

    pub async fn attach(
        coordinator: &Coordinator,
        worker: i64,
        task_id: i64,
        label: AttachmentLabel,
        text: &str,
    ) -> Result<i64, WorkerCallError> {
        let request = AddAttachmentRequest {
            task_id,
            label: worker::AttachmentLabel::from(label).into(),
            text: text.into(),
        };
        let checked = NewAttachment::checked(request, coordinator.config.attachment_bytes);
        let added = coordinator.add_attachment(worker, &checked.unwrap()).await;
        added.map(|id| id.0)
    }

    async fn read(
        coordinator: &Coordinator,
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

        execute(coordinator, "UPDATE claims SET ended_at_ms = 1").await;
        assert_eq!(start(coordinator, ada).await, task);
        let under_the_new_claim = attach(Plan, "- One").await.unwrap();
        assert_ne!(under_the_new_claim, first);
        let kept = coordinator.task(TaskId(task)).await.unwrap().attachments;
        let kept: Vec<_> = kept.iter().map(|attachment| attachment.id.0).collect();
        assert_eq!(kept, [first, second, under_the_new_claim]);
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
        execute(coordinator, "UPDATE claims SET ended_at_ms = 1").await;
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
                worker: worker.into(),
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
}
