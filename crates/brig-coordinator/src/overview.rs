use brig_domain::{TaskId, TaskState};
use jiff::Timestamp;

use crate::silence::Silence;
use crate::store::StoredWorker;
use crate::{Coordinator, StoreError, Worker, WorkerStanding};

/// What needs the Operator and which Workers are free, all read at one moment.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Overview {
    /// The Tasks that wait for the Operator, the one that has waited longest first.
    pub waiting: Vec<WaitingTask>,
    /// Every Worker whose name is taken, by name.
    pub workers: Vec<Worker>,
    /// How many rows of Refusals the Operator still has to look at.
    pub unseen_refusals: usize,
}

/// A Task that waits for the Operator. Nothing in it is a Worker's own words.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WaitingTask {
    /// The id.
    pub id: TaskId,
    /// The title.
    pub title: String,
    /// The name of the Project it belongs to.
    pub project: String,
    /// Where it stands.
    pub state: TaskState,
    /// Since when it has waited: for a review or for a word on why its Worker is stuck, whichever
    /// came first.
    pub waits_since: Option<Timestamp>,
    /// The name of the Worker that holds it.
    pub worker: String,
    /// Whether that Worker said that it is stuck and has not carried on since.
    pub is_stuck: bool,
    /// Whether that Worker is silent.
    pub is_worker_silent: bool,
}

impl Overview {
    /// The Workers that are silent, by name.
    pub fn silent_workers(&self) -> impl Iterator<Item = &Worker> {
        self.workers.iter().filter(|worker| worker.is_silent)
    }

    /// The Workers that can take no Task until the Operator does something about them, by name:
    /// those that are not finished and those whose port is taken.
    pub fn unavailable_workers(&self) -> impl Iterator<Item = &Worker> {
        self.workers.iter().filter(|worker| {
            matches!(
                worker.standing,
                WorkerStanding::Pending | WorkerStanding::PortTaken(_)
            )
        })
    }

    /// The Workers that could take a Task now, by name.
    pub fn free_workers(&self) -> impl Iterator<Item = &Worker> {
        self.workers.iter().filter(|worker| worker.is_free())
    }
}

impl WaitingTask {
    fn held_by(worker: &StoredWorker, silence: &Silence<'_>) -> Option<Self> {
        let task = worker.held_task.as_ref()?;
        let state = if task.waits_for_review {
            TaskState::WaitingForReview
        } else {
            TaskState::Claimed
        };
        waits_for_operator(state, task.is_stuck).then(|| Self {
            id: task.id,
            title: task.title.clone(),
            project: task.project.clone(),
            state,
            waits_since: task.waits_since,
            worker: worker.name.clone(),
            is_stuck: task.is_stuck,
            is_worker_silent: worker.is_silent(silence),
        })
    }
}

pub const fn waits_for_operator(state: TaskState, is_stuck: bool) -> bool {
    matches!(state, TaskState::WaitingForReview) || is_stuck
}

impl Coordinator {
    /// What needs the Operator and which Workers are free. It leaves out what was refused in the
    /// last second, which is not written yet, so that a reader that follows [`crate::Update`]
    /// writes nothing.
    pub async fn overview(&self) -> Result<Overview, StoreError> {
        let (workers, refusals) = self.store.workers_and_refusals().await?;
        let silence = self.silence();
        let mut waiting: Vec<_> = workers
            .iter()
            .filter_map(|worker| WaitingTask::held_by(worker, &silence))
            .collect();
        waiting.sort_by_key(|task| (task.waits_since, task.id.0));
        let workers = workers.into_iter();
        Ok(Overview {
            waiting,
            workers: workers
                .map(|worker| self.as_it_is(worker, &silence))
                .collect(),
            unseen_refusals: refusals.iter().filter(|row| row.is_to_be_seen()).count(),
        })
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use brig_domain::TaskFilter;

    use super::*;
    use crate::Clock;
    use crate::claims::tests::cancel;
    use crate::implementing::tests::Building;
    use crate::waiting::tests::say_stuck;

    impl Building {
        async fn overview(&self) -> Overview {
            let coordinator = self.coordinator();
            let overview = coordinator.overview().await.unwrap();
            let tasks = coordinator.tasks(&TaskFilter::default()).await.unwrap();
            let waits = tasks.iter().filter(|task| task.waits_for_operator());
            assert_eq!(overview.waiting.len(), waits.count());
            overview
        }

        async fn waiting(&self) -> Vec<(TaskState, bool)> {
            let waiting = self.overview().await.waiting.into_iter();
            waiting.map(|task| (task.state, task.is_stuck)).collect()
        }

        async fn is_stuck(&self) {
            let stuck = say_stuck(self.coordinator(), self.worker, self.task, "Why?");
            stuck.await.unwrap();
        }
    }

    #[tokio::test]
    async fn a_task_waits_once_whatever_it_waits_for_and_not_once_it_is_approved() {
        let (building, _) = Building::waits_with_all_built().await;
        let review = TaskState::WaitingForReview;
        assert_eq!(building.waiting().await, [(review, false)]);
        building.is_stuck().await;
        assert_eq!(building.waiting().await, [(review, true)]);
        building.is_approved().await;
        assert_eq!(building.waiting().await, []);
        building.is_stuck().await;
        assert_eq!(building.waiting().await, [(TaskState::Claimed, true)]);
        cancel(building.coordinator(), building.task).await.unwrap();
        assert_eq!(building.waiting().await, []);
    }

    #[tokio::test]
    async fn a_stuck_worker_that_falls_silent_is_both_and_one_that_waits_for_review_is_not() {
        let quiet = Duration::from_mins(20);
        let (time, clock) = Clock::set_at(Timestamp::UNIX_EPOCH);
        let building = Building::waits(clock).await;
        building.is_stuck().await;
        time.pass(quiet);
        let overview = building.overview().await;
        assert!(!overview.waiting[0].is_worker_silent);
        assert_eq!(overview.silent_workers().count(), 0);

        building.is_sent_back().await;
        building.is_stuck().await;
        time.pass(quiet);
        let overview = building.overview().await;
        assert!(overview.waiting[0].is_worker_silent && overview.waiting[0].is_stuck);
        let silent: Vec<_> = overview.silent_workers().collect();
        assert_eq!(silent.len(), 1);
        assert_eq!(silent[0].name, overview.waiting[0].worker);
        time.correct(Timestamp::UNIX_EPOCH);
        assert_eq!(building.overview().await.silent_workers().count(), 1);
    }
}
