use std::future::pending;

use brig_domain::TaskId;
use tokio::sync::broadcast;
use tokio::sync::broadcast::error::RecvError;

use crate::to_its_end::ToItsEnd;
use crate::usage_updates::FollowedUsage;

const KEPT_FOR_A_SLOW_READER: usize = 64;

/// Something the Coordinator shows that is no longer what it was.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Update {
    /// What the Coordinator says about itself.
    Status,
    /// Which board sessions there are: every one has ended.
    BoardSessions,
    /// Which Workers are silent.
    Silence,
    /// Which Workers there are, or which of them can work.
    Workers,
    /// On which Workers a pane is open.
    Panes,
    /// A Task: its fields, where it stands or its history. What is shown of other Tasks may have
    /// changed with it, as of one that depends on it.
    Task(TaskId),
    /// Which Projects there are, or the name of one.
    Project,
    /// Which Repositories there are, or what is registered about one.
    Repositories,
    /// What was refused, or how much of it the Operator has seen. However many
    /// Refusals there are, this is told at most once a second, beside once for each time the
    /// Operator marks them.
    Refusals,
    /// Which review worktrees are Leftovers. A kept commit comes and goes with its Task's update.
    Leftovers,
}

#[derive(Debug, Clone, Copy)]
pub enum Unstored {
    Status,
    Silence,
    Panes,
}

/// The feed of updates from the moment it was asked for.
#[derive(Debug)]
pub struct Updates(broadcast::Receiver<Update>);

impl Updates {
    /// Waits for the next update. None tells a reader that was too slow that it missed some, and
    /// they may have been of any kind.
    pub async fn next(&mut self) -> Option<Update> {
        match self.0.recv().await {
            Ok(update) => Some(update),
            Err(RecvError::Lagged(_)) => None,
            Err(RecvError::Closed) => pending().await,
        }
    }

    #[cfg(test)]
    pub fn at_once(&mut self) -> Option<Update> {
        self.0.try_recv().ok()
    }

    /// Passes over every update that is there already. For a reader that is about to read again,
    /// and so sees what they were about.
    pub fn skip_to_now(&mut self) {
        self.0 = self.0.resubscribe();
    }
}

#[derive(Clone)]
pub struct Feed {
    updates: broadcast::Sender<Update>,
    pub usage: FollowedUsage,
}

impl Feed {
    pub fn new() -> Self {
        Self {
            updates: broadcast::channel(KEPT_FOR_A_SLOW_READER).0,
            usage: FollowedUsage::default(),
        }
    }

    pub fn follow(&self) -> Updates {
        Updates(self.updates.subscribe())
    }

    pub fn tell(&self, update: Update, _: &ToItsEnd) {
        if let Update::Task(task) = update {
            self.usage.may_have_changed(task);
        }
        let _ = self.updates.send(update);
    }

    pub fn tell_unstored(&self, unstored: Unstored) {
        let _ = self.updates.send(match unstored {
            Unstored::Status => Update::Status,
            Unstored::Silence => Update::Silence,
            Unstored::Panes => Update::Panes,
        });
    }
}

#[cfg(test)]
mod tests {
    use std::iter::from_fn;

    use brig_domain::{AttachmentId, AttachmentLabel, NewSendBack, ProjectRename, WorkerRemoval};
    use brig_proto::host::{
        AddTasksRequest, EditTaskRequest, NewTask, Priority, RejectRequest, SendBackRequest,
        TaskKind,
    };
    use brig_proto::worker::{ChecksResult, DeclareRequest};

    use super::*;
    use crate::attachments::tests::{attach, guide};
    use crate::claims::tests::{add, cancel, hand_in_a_report, live, next, release, served, start};
    use crate::declarations::tests::declare;
    use crate::implementing::tests::Building;
    use crate::verdicts::tests::{REVIEW_FIRST, says};
    use crate::waiting::tests::say_stuck;
    use crate::{Clock, Door};

    fn told(updates: &mut Updates) -> Vec<Update> {
        let mut told: Vec<_> = from_fn(|| updates.at_once()).collect();
        told.retain(|update| *update != Update::Silence);
        told
    }

    #[tokio::test]
    async fn every_change_to_a_task_is_told() {
        let served = served(Clock::system()).await;
        let coordinator = &served.coordinator;
        let mut updates = coordinator.updates();
        let task = add(coordinator, "web", Priority::Normal, &[]).await;
        let changed = vec![Update::Task(TaskId(task))];
        assert_eq!(told(&mut updates), changed);

        let edit = EditTaskRequest {
            id: task,
            title: Some("Look again".into()),
            ..Default::default()
        };
        let edit = edit.try_into().unwrap();
        coordinator.edit_task(&edit, Door::Socket).await.unwrap();
        assert_eq!(told(&mut updates), changed);
        guide(coordinator, task, "- Mind this").await.unwrap();
        assert_eq!(told(&mut updates), changed);

        let ada = live(coordinator, "ada").await;
        assert_eq!(told(&mut updates), [Update::Workers; 2]);
        start(coordinator, ada).await;
        assert_eq!(told(&mut updates), changed);
        assert_eq!(next(coordinator, ada).await, Some((task, false)));
        assert_eq!(told(&mut updates), []);
        say_stuck(coordinator, ada, task, "Why?").await.unwrap();
        assert_eq!(told(&mut updates), changed);
        coordinator.resume(ada, TaskId(task)).await.unwrap();
        assert_eq!(told(&mut updates), changed);
        release(coordinator, task).await.unwrap();
        assert_eq!(told(&mut updates), changed);

        start(coordinator, ada).await;
        let label = AttachmentLabel::FollowUp;
        assert_eq!(told(&mut updates), changed);
        let follow_up = attach(coordinator, ada, task, label, "- Later").await;
        let follow_up = AttachmentId(follow_up.unwrap());
        assert_eq!(told(&mut updates), changed);
        let again = attach(coordinator, ada, task, label, "- Later").await;
        assert_eq!(again.unwrap(), follow_up.0);
        assert_eq!(told(&mut updates), []);
        hand_in_a_report(coordinator, ada, task).await;
        assert_eq!(told(&mut updates), changed.repeat(4));
        for expected in [&changed[..], &[]] {
            let marked = coordinator.mark_follow_up(follow_up, true, Door::Socket);
            marked.await.unwrap();
            assert_eq!(told(&mut updates), expected);
        }

        let other = add(coordinator, "web", Priority::Normal, &[]).await;
        let changed = vec![Update::Task(TaskId(other))];
        start(coordinator, ada).await;
        assert_eq!(told(&mut updates), changed.repeat(2));
        let removal = WorkerRemoval {
            name: "ada".parse().unwrap(),
            id: None,
            is_forced: true,
        };
        coordinator
            .remove_worker(removal, Door::Socket)
            .await
            .unwrap();
        assert_eq!(told(&mut updates), [changed[0], Update::Workers]);
        coordinator.free_worker_name(ada).await.unwrap();
        assert_eq!(told(&mut updates), [Update::Workers]);
        cancel(coordinator, other).await.unwrap();
        assert_eq!(told(&mut updates), changed);
        cancel(coordinator, other).await.unwrap_err();
        assert_eq!(told(&mut updates), []);

        let rename = ProjectRename {
            old_name: "web".parse().unwrap(),
            new_name: "site".parse().unwrap(),
        };
        coordinator
            .rename_project(&rename, Door::Socket)
            .await
            .unwrap();
        assert_eq!(told(&mut updates), [Update::Project]);
        let another = "shop".parse().unwrap();
        let created = coordinator.create_project(&another, Door::Socket);
        created.await.unwrap();
        assert_eq!(told(&mut updates), [Update::Project]);
    }

    #[tokio::test]
    async fn a_task_added_from_a_follow_up_tells_of_the_one_it_came_from_too() {
        let served = served(Clock::system()).await;
        let coordinator = &served.coordinator;
        let task = add(coordinator, "web", Priority::Normal, &[]).await;
        let ada = live(coordinator, "ada").await;
        start(coordinator, ada).await;
        let label = AttachmentLabel::FollowUp;
        let follow_up = attach(coordinator, ada, task, label, "- Later").await;
        let added = NewTask {
            project: "web".into(),
            kind: TaskKind::Report.into(),
            title: "Later".into(),
            description: Some("- Later".into()),
            follow_up: Some(follow_up.unwrap()),
            ..Default::default()
        };
        let tasks = vec![added];
        let tasks = AddTasksRequest { tasks }.try_into().unwrap();
        let mut updates = coordinator.updates();
        let added = coordinator.add_tasks(&tasks, Door::Socket).await.unwrap();
        let mut told = told(&mut updates);
        told.sort_by_key(|update| *update != Update::Task(TaskId(task)));
        let expected = [Update::Task(TaskId(task)), Update::Task(added.ids[0])];
        assert_eq!(told, expected);
    }

    #[tokio::test]
    async fn every_step_of_a_change_and_every_decision_is_told() {
        let building = Building::of(&["schema"]).await;
        let (coordinator, task) = (building.coordinator(), building.task);
        let changed = [Update::Task(TaskId(task))];
        let mut updates = coordinator.updates();
        let head = building.commits(&[("a", "a\n")]);
        building.implement_first(&head).await.unwrap();
        assert_eq!(told(&mut updates), changed.repeat(2));
        let raise = |request: &mut DeclareRequest| {
            request.touches_interface = true;
        };
        let declared = declare(coordinator, building.worker, task, "schema", raise);
        declared.await.unwrap();
        assert_eq!(told(&mut updates), changed);
        let checked = building.check("schema", &head, ChecksResult::Pass);
        checked.await.unwrap();
        assert_eq!(told(&mut updates), changed.repeat(2));

        let judged = vec![says("schema", Some(&head))];
        building.recommends(REVIEW_FIRST, judged).await.unwrap();
        assert_eq!(told(&mut updates), changed.repeat(2));
        let verdict_id = building.verdict().await.unwrap().id.0;
        let request = SendBackRequest {
            id: task,
            verdict_id,
            text: "- Name it".into(),
        };
        let sent = NewSendBack::checked(request, 1_024).unwrap();
        coordinator.send_back(&sent, Door::Socket).await.unwrap();
        assert_eq!(told(&mut updates), changed);

        let building = Building::waits(Clock::system()).await;
        let coordinator = building.coordinator();
        let mut updates = coordinator.updates();
        let rejection = RejectRequest {
            id: building.task,
            verdict_id: building.verdict().await.unwrap().id.0,
            reason: None,
        };
        let rejection = rejection.try_into().unwrap();
        coordinator.reject(&rejection, Door::Board).await.unwrap();
        let changed = [Update::Task(TaskId(building.task))];
        assert_eq!(told(&mut updates), changed);
    }

    #[tokio::test]
    async fn a_reader_about_to_read_again_passes_over_what_is_there() {
        let feed = Feed::new();
        let mut updates = feed.follow();
        for _ in 0..=KEPT_FOR_A_SLOW_READER {
            feed.tell_unstored(Unstored::Status);
        }
        assert_eq!(updates.next().await, None);
        updates.skip_to_now();
        feed.tell_unstored(Unstored::Panes);
        assert_eq!(told(&mut updates), [Update::Panes]);
    }
}
