use std::collections::BTreeMap;
use std::collections::btree_map::Entry;
use std::error::Error;
use std::mem;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use brig_domain::{RefusalGroup, RefusalRowKind, TaskId};
use brig_proto::RefusalKind;
use brig_proto::worker::{Refusal, RefusalReason};
use jiff::Timestamp;
use tokio::sync::Notify;
use tonic::body::Body;
use tonic::codegen::http::Response;
use tonic::{Code, Status};

use crate::alerts::Alerts;
use crate::store::Store;
use crate::{Coordinator, StoreError, Update};

const BETWEEN_WRITES: Duration = Duration::from_secs(1);

/// The Refusals of one kind that one Worker was given. Nothing in it is a Worker's own words.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RefusalRow {
    /// The id of the Worker, known from the port that was called. Names are used again, and ids
    /// never are.
    pub worker_id: i64,
    /// The name of the Worker.
    pub worker: String,
    /// Whether the Worker was removed since.
    pub is_removed: bool,
    /// The kind.
    pub kind: RefusalRowKind,
    /// How many there were.
    pub count: u64,
    /// When the first was.
    pub first_at: Timestamp,
    /// When the last was.
    pub last_at: Timestamp,
    /// Whether the Operator has seen them all.
    pub is_seen: bool,
    /// The name of the call the last one refused, when it was one the Coordinator knows.
    pub call: Option<String>,
    /// The reason of the last one, when the kind does not say it all.
    pub reason: Option<RefusalReason>,
    /// The Task the last one was about, when the Worker may name it.
    pub task: Option<TaskId>,
    /// The field of the request that failed in the last one, when one did.
    pub field: Option<String>,
}

impl RefusalRow {
    /// Whether the row counts among those the Operator still has to look at: it is of the boundary
    /// group and holds a Refusal the Operator has not seen.
    #[must_use]
    pub fn is_to_be_seen(&self) -> bool {
        self.kind.group() == RefusalGroup::Boundary && !self.is_seen
    }
}

/// What the Operator was shown of one row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ShownRefusals {
    /// The id of the Worker.
    pub worker_id: i64,
    /// The kind.
    pub kind: RefusalRowKind,
    /// How many Refusals the row held then.
    pub count: u64,
}

pub type Unwritten = BTreeMap<(i64, RefusalRowKind), Folded>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Folded {
    pub count: i64,
    pub first_at: Timestamp,
    pub last_at: Timestamp,
    pub detail: Detail,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Detail {
    pub call: Option<&'static str>,
    pub reason: Option<RefusalReason>,
    pub task: Option<TaskId>,
    pub field: Option<String>,
}

impl Folded {
    fn followed_by(self, later: Self) -> Self {
        Self {
            count: self.count.saturating_add(later.count),
            first_at: self.first_at,
            last_at: self.last_at.max(later.last_at),
            detail: later.detail,
        }
    }
}

#[derive(Default)]
pub struct Refusals {
    unwritten: Mutex<Unwritten>,
    added: Notify,
    writing: tokio::sync::Mutex<()>,
}

impl Refusals {
    fn unwritten(&self) -> MutexGuard<'_, Unwritten> {
        self.unwritten
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    fn add(&self, worker: i64, kind: RefusalRowKind, new: Folded) {
        match self.unwritten().entry((worker, kind)) {
            Entry::Vacant(entry) => {
                entry.insert(new);
            }
            Entry::Occupied(mut entry) => {
                let earlier = entry.get().clone();
                entry.insert(earlier.followed_by(new));
            }
        }
        self.added.notify_one();
    }

    fn put_back(&self, refusals: Unwritten) {
        let mut unwritten = self.unwritten();
        for (row, earlier) in refusals {
            let folded = match unwritten.remove(&row) {
                Some(later) => earlier.followed_by(later),
                None => earlier,
            };
            unwritten.insert(row, folded);
        }
    }

    async fn write_to(&self, store: &Store, alerts: &Alerts) -> Result<(), StoreError> {
        let _one_at_a_time = self.writing.lock().await;
        let refusals = mem::take(&mut *self.unwritten());
        if refusals.is_empty() {
            return Ok(());
        }
        let result = store.add_refusals(&refusals).await;
        if result.is_err() {
            self.put_back(refusals);
            self.added.notify_one();
        } else if refusals
            .keys()
            .any(|(_, kind)| *kind == RefusalRowKind::Identity)
        {
            alerts.look_again();
        }
        result
    }
}

impl Coordinator {
    /// Every Refusal there was, by the Worker's name and then in the order of the kinds.
    pub async fn refusals(&self) -> Result<Vec<RefusalRow>, StoreError> {
        self.write_refusals().await?;
        self.written_refusals().await
    }

    /// The same rows without what was refused in the last second, which is not written yet. For a
    /// reader that follows [`Update::Refusals`], so that reading writes nothing.
    pub async fn written_refusals(&self) -> Result<Vec<RefusalRow>, StoreError> {
        let mut rows = self.store.refusals().await?;
        rows.sort_by(|a, b| {
            let (of_a, of_b) = ((&a.worker, a.worker_id), (&b.worker, b.worker_id));
            (of_a, a.kind).cmp(&(of_b, b.kind))
        });
        Ok(rows)
    }

    /// How many rows the Operator still has to look at.
    pub async fn unseen_refusals(&self) -> Result<usize, StoreError> {
        let rows = self.refusals().await?;
        Ok(rows.iter().filter(|row| row.is_to_be_seen()).count())
    }

    /// Marks as seen what the Operator was shown, and nothing that was refused since. Only the board
    /// calls this. Once begun this runs to its end, also when the caller stops waiting for it.
    pub async fn mark_refusals_seen(
        self: &Arc<Self>,
        shown: Vec<ShownRefusals>,
    ) -> Result<(), StoreError> {
        self.to_its_end(move |coordinator| async move {
            if coordinator.store.mark_refusals_seen(&shown).await? {
                coordinator.tell(Update::Refusals);
            }
            Ok(())
        })
        .await
    }

    pub(crate) async fn write_refusals(&self) -> Result<(), StoreError> {
        let (refusals, store) = (Arc::clone(&self.refusals), self.store.clone());
        let alerts = Arc::clone(&self.alerts);
        let to_its_end = tokio::spawn(async move { refusals.write_to(&store, &alerts).await });
        to_its_end
            .await
            .unwrap_or(Err(StoreError::Write(sqlx::Error::WorkerCrashed)))
    }

    pub(crate) async fn write_refusals_or_log(&self) {
        if let Err(error) = self.write_refusals().await {
            let error: &dyn Error = &error;
            tracing::warn!(error, "could not write what was refused");
        }
    }

    pub(crate) async fn keep_writing_refusals(self: &Arc<Self>) -> ! {
        loop {
            self.refusals.added.notified().await;
            self.to_its_end(|coordinator| async move {
                coordinator.write_refusals_or_log().await;
                coordinator.tell(Update::Refusals);
            })
            .await;
            self.clock.sleep(BETWEEN_WRITES).await;
        }
    }
}

#[derive(Debug, thiserror::Error)]
#[error("the call is about Task {0}")]
pub struct AboutTask(pub TaskId);

#[derive(Clone)]
pub struct Recorder {
    coordinator: Arc<Coordinator>,
    worker: i64,
}

impl Recorder {
    pub fn new(coordinator: Arc<Coordinator>, worker: i64) -> Self {
        Self {
            coordinator,
            worker,
        }
    }

    pub fn record(&self, kind: RefusalRowKind, detail: Detail) {
        let at = self.coordinator.clock.now();
        let new = Folded {
            count: 1,
            first_at: at,
            last_at: at,
            detail,
        };
        self.coordinator.refusals.add(self.worker, kind, new);
    }

    pub fn record_answer(&self, call: Option<&'static str>, answer: &Response<Body>) {
        let status = answer.extensions().get::<Status>().cloned();
        let status = status.or_else(|| Status::from_header_map(answer.headers()));
        if let Some(status) = status {
            self.record_status(call, &status);
        }
    }

    fn record_status(&self, call: Option<&'static str>, status: &Status) {
        let refusal = Refusal::from_status(status);
        let kind = match (&refusal, status.code()) {
            (Some(refusal), _) => refusal.reason().kind(),
            (None, code @ (Code::Unauthenticated | Code::Unimplemented | Code::OutOfRange)) => {
                RefusalKind::without_detail(code)
            }
            (None, _) => return,
        };
        let task = status
            .source()
            .and_then(|source| source.downcast_ref())
            .map(|AboutTask(task)| *task);
        let detail = Detail {
            call,
            reason: refusal.as_ref().map(Refusal::reason),
            task,
            field: refusal.and_then(|refusal| refusal.field),
        };
        self.record(kind.into(), detail);
    }
}

#[cfg(test)]
pub mod tests {
    use brig_domain::WorkerRemoval;
    use sqlx::query_scalar;
    use tokio::task::yield_now;

    use super::*;
    use crate::claims::tests::execute;
    use crate::server::tests::{Served, new_worker};
    use crate::{Clock, Door};

    pub async fn counts(coordinator: &Coordinator) -> Vec<(RefusalRowKind, u64)> {
        let rows = coordinator.refusals().await.unwrap();
        rows.into_iter().map(|row| (row.kind, row.count)).collect()
    }

    async fn recorder(served: &Served, name: &str) -> Recorder {
        let coordinator = &served.coordinator;
        let registered = coordinator
            .register_worker(new_worker(name), Door::Socket)
            .await;
        Recorder::new(Arc::clone(coordinator), registered.unwrap().worker)
    }

    async fn rows_written(served: &Served) -> i64 {
        let count = query_scalar("SELECT count(*) FROM refusals");
        let count = count.fetch_one(served.coordinator.store.pool()).await;
        count.unwrap()
    }

    fn detail(reason: RefusalReason) -> Detail {
        Detail {
            reason: Some(reason),
            ..Detail::default()
        }
    }

    #[tokio::test]
    async fn a_worker_has_one_row_for_each_kind_with_the_latest_detail_and_keeps_it() {
        let (time, clock) = Clock::set_at(Timestamp::constant(1, 0));
        let served = Served::new(clock).await;
        let grace = recorder(&served, "grace").await;
        let ada = recorder(&served, "ada").await;
        let malformed = RefusalRowKind::Malformed;
        grace.record(malformed, detail(RefusalReason::NotGrpc));
        ada.record(RefusalRowKind::ResetFlood, Detail::default());
        ada.record(malformed, detail(RefusalReason::NotGrpc));
        time.set(Timestamp::constant(2, 0));
        ada.record(malformed, detail(RefusalReason::NotCanonical));
        assert_eq!(served.coordinator.refusals().await.unwrap().len(), 3);
        time.set(Timestamp::constant(3, 0));
        let last = Detail {
            call: Some("GetTask"),
            field: Some("task_id".into()),
            ..detail(RefusalReason::Field)
        };
        ada.record(malformed, last);

        let row = |worker: &str, kind, count, last_at| RefusalRow {
            worker_id: if worker == "ada" {
                ada.worker
            } else {
                grace.worker
            },
            worker: worker.into(),
            is_removed: false,
            kind,
            count,
            first_at: Timestamp::constant(1, 0),
            last_at: Timestamp::constant(last_at, 0),
            is_seen: false,
            call: None,
            reason: None,
            task: None,
            field: None,
        };
        let expected = [
            RefusalRow {
                call: Some("GetTask".into()),
                reason: Some(RefusalReason::Field),
                field: Some("task_id".into()),
                ..row("ada", malformed, 3, 3)
            },
            row("ada", RefusalRowKind::ResetFlood, 1, 1),
            RefusalRow {
                reason: Some(RefusalReason::NotGrpc),
                ..row("grace", malformed, 1, 1)
            },
        ];
        let served = served.restart(async || {}).await;
        assert_eq!(served.coordinator.refusals().await.unwrap(), expected);
    }

    #[tokio::test]
    async fn a_refusal_is_written_without_being_asked_for() {
        let served = Served::new(Clock::system()).await;
        let ada = recorder(&served, "ada").await;
        ada.record(RefusalRowKind::Identity, Detail::default());
        while rows_written(&served).await == 0 {
            yield_now().await;
        }
    }

    #[tokio::test]
    async fn what_could_not_be_written_is_kept_and_written_later() {
        let served = Served::new(Clock::system()).await;
        let coordinator = &served.coordinator;
        let ada = recorder(&served, "ada").await;
        execute(coordinator, "ALTER TABLE refusals RENAME TO elsewhere").await;
        for reason in [RefusalReason::NotGrpc, RefusalReason::NotCanonical] {
            ada.record(RefusalRowKind::Malformed, detail(reason));
            assert!(coordinator.refusals().await.is_err());
        }
        execute(coordinator, "ALTER TABLE elsewhere RENAME TO refusals").await;
        let rows = coordinator.refusals().await.unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].count, 2);
        assert_eq!(rows[0].reason, Some(RefusalReason::NotCanonical));
    }

    #[tokio::test]
    async fn what_could_not_be_written_is_tried_again_without_another_refusal() {
        let (time, clock) = Clock::set_at(Timestamp::UNIX_EPOCH);
        let served = Served::new(clock).await;
        let coordinator = &served.coordinator;
        let ada = recorder(&served, "ada").await;
        execute(coordinator, "ALTER TABLE refusals RENAME TO elsewhere").await;
        ada.record(RefusalRowKind::Identity, Detail::default());
        for _ in 0..20 {
            assert!(coordinator.refusals().await.is_err());
        }
        execute(coordinator, "ALTER TABLE elsewhere RENAME TO refusals").await;
        let until_written = async {
            while rows_written(&served).await == 0 {
                time.pass(BETWEEN_WRITES);
                yield_now().await;
            }
        };
        let real_time = Clock::system();
        tokio::select! {
            () = until_written => {}
            () = real_time.sleep(Duration::from_secs(10)) => panic!("it was not written"),
        }
    }

    #[tokio::test]
    async fn a_reader_that_gives_up_at_any_moment_makes_nothing_count_twice() {
        const READERS: u64 = 200;
        let served = Served::new(Clock::system()).await;
        let coordinator = &served.coordinator;
        let ada = recorder(&served, "ada").await;
        for patience in 0..READERS {
            ada.record(RefusalRowKind::Rate, Detail::default());
            let gives_up = async {
                for _ in 0..patience {
                    yield_now().await;
                }
            };
            tokio::select! {
                rows = coordinator.refusals() => drop(rows.unwrap()),
                () = gives_up => {}
            }
        }
        let expected = [(RefusalRowKind::Rate, READERS)];
        assert_eq!(counts(coordinator).await, expected);
    }

    #[tokio::test]
    async fn only_boundary_rows_with_something_not_seen_are_counted() {
        let served = Served::new(Clock::system()).await;
        let coordinator = &served.coordinator;
        let ada = recorder(&served, "ada").await;
        let grace = recorder(&served, "grace").await;
        assert_eq!(coordinator.unseen_refusals().await.unwrap(), 0);
        for kind in [
            RefusalRowKind::OutOfOrder,
            RefusalRowKind::TryAgain,
            RefusalRowKind::CoordinatorsFault,
            RefusalRowKind::ConnectionOverCap,
        ] {
            ada.record(kind, Detail::default());
        }
        assert_eq!(coordinator.unseen_refusals().await.unwrap(), 0);
        for recorder in [&ada, &ada, &grace] {
            recorder.record(RefusalRowKind::Rate, Detail::default());
        }
        ada.record(RefusalRowKind::Identity, Detail::default());
        assert_eq!(coordinator.unseen_refusals().await.unwrap(), 3);

        execute(coordinator, "UPDATE refusals SET seen_count = count").await;
        assert_eq!(coordinator.unseen_refusals().await.unwrap(), 0);
        let rows = coordinator.refusals().await.unwrap();
        assert!(rows.iter().all(|row| row.is_seen));
        grace.record(RefusalRowKind::Rate, Detail::default());
        assert_eq!(coordinator.unseen_refusals().await.unwrap(), 1);
        let rows = coordinator.refusals().await.unwrap();
        let not_seen: Vec<_> = rows.iter().filter(|row| !row.is_seen).collect();
        assert_eq!(not_seen.len(), 1);
        assert_eq!(
            (not_seen[0].worker.as_str(), not_seen[0].count),
            ("grace", 2)
        );
    }

    async fn shown(coordinator: &Coordinator) -> Vec<ShownRefusals> {
        let rows = coordinator.written_refusals().await.unwrap();
        let shown = rows.iter().map(|row| ShownRefusals {
            worker_id: row.worker_id,
            kind: row.kind,
            count: row.count,
        });
        shown.collect()
    }

    #[tokio::test]
    async fn only_what_was_shown_is_marked_however_soon_another_one_comes() {
        let clock = Clock::set_at(Timestamp::constant(1, 0)).1;
        let served = Served::new(clock).await;
        let coordinator = &served.coordinator;
        let ada = recorder(&served, "ada").await;
        let (rate, size) = (RefusalRowKind::Rate, RefusalRowKind::Size);
        ada.record(rate, Detail::default());
        coordinator.write_refusals().await.unwrap();
        let before = shown(coordinator).await;
        ada.record(rate, Detail::default());
        ada.record(size, Detail::default());
        assert_eq!(shown(coordinator).await, before, "they are folded");
        let mark = coordinator.mark_refusals_seen(before.clone());
        mark.await.unwrap();
        assert_eq!(coordinator.unseen_refusals().await.unwrap(), 2);

        let all = shown(coordinator).await;
        let mark = coordinator.mark_refusals_seen(all);
        mark.await.unwrap();
        assert_eq!(coordinator.unseen_refusals().await.unwrap(), 0);
        let late = coordinator.mark_refusals_seen(before);
        late.await.unwrap();
        assert_eq!(coordinator.unseen_refusals().await.unwrap(), 0);
        ada.record(rate, Detail::default());
        assert_eq!(coordinator.unseen_refusals().await.unwrap(), 1);

        let more_than_there_are = ShownRefusals {
            worker_id: ada.worker,
            kind: rate,
            count: u64::MAX,
        };
        let mark = coordinator.mark_refusals_seen(vec![more_than_there_are]);
        mark.await.unwrap();
        ada.record(rate, Detail::default());
        assert_eq!(coordinator.unseen_refusals().await.unwrap(), 1);
    }

    #[tokio::test]
    async fn a_removed_worker_keeps_its_rows_apart_from_one_of_the_same_name() {
        let served = Served::new(Clock::system()).await;
        let coordinator = &served.coordinator;
        let first = recorder(&served, "ada").await;
        first.record(RefusalRowKind::Rate, Detail::default());
        let removal = WorkerRemoval {
            name: "ada".parse().unwrap(),
            id: None,
            is_forced: false,
        };
        let removed = coordinator.remove_worker(removal, Door::Socket);
        removed.await.unwrap();
        coordinator.free_worker_name(first.worker).await.unwrap();
        let second = recorder(&served, "ada").await;
        second.record(RefusalRowKind::Identity, Detail::default());
        second.record(RefusalRowKind::Rate, Detail::default());
        let rows = coordinator.refusals().await.unwrap();
        let rows: Vec<_> = rows
            .iter()
            .map(|row| (row.worker_id, row.is_removed, row.kind))
            .collect();
        let expected = [
            (first.worker, true, RefusalRowKind::Rate),
            (second.worker, false, RefusalRowKind::Identity),
            (second.worker, false, RefusalRowKind::Rate),
        ];
        assert_eq!(rows, expected);
        assert_eq!(coordinator.unseen_refusals().await.unwrap(), 3);
    }

    #[tokio::test]
    async fn a_flood_is_told_at_most_once_a_second() {
        let (time, clock) = Clock::set_at(Timestamp::UNIX_EPOCH);
        let served = Served::new(clock).await;
        let coordinator = &served.coordinator;
        let ada = recorder(&served, "ada").await;
        let mut updates = coordinator.updates();
        ada.record(RefusalRowKind::Rate, Detail::default());
        while updates.next().await != Some(Update::Refusals) {}
        for _ in 0..1_000 {
            ada.record(RefusalRowKind::Rate, Detail::default());
            coordinator.refusals().await.unwrap();
        }
        let quiet = async { while updates.next().await != Some(Update::Refusals) {} };
        let real_time = Clock::system();
        tokio::select! {
            () = quiet => panic!("it was told again within the second"),
            () = real_time.sleep(Duration::from_millis(50)) => {}
        }
        time.pass(BETWEEN_WRITES);
        while updates.next().await != Some(Update::Refusals) {}
        assert_eq!(counts(coordinator).await, [(RefusalRowKind::Rate, 1_001)]);
    }
}
