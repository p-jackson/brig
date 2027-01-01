use std::error::Error;
use std::sync::Arc;

use brig_domain::{
    MissedUsage, Spent, SpentOn, TaskId, Usage, UsageFilter, UsageOfClaim, UsageRow,
};
use brig_proto::UnreadExport;
use brig_proto::otlp::ExportLogsServiceResponse;
use brig_proto::otlp::logs_service_server::LogsService;
use brig_proto::worker::RefusalReason;
use jiff::Timestamp;
use tokio::sync::Mutex;
use tokio::task::spawn_blocking;
use tonic::{Request, Response, Status};

use crate::worker_port::WorkerPort;
use crate::workers::to_its_end;
use crate::{Coordinator, ReadError, StoreError};

/// One request to the model that a Worker's Claude Code reported.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecordedUsage {
    /// The id of the row. A row that came in later has a higher one.
    pub id: i64,
    /// The id of the Worker, known from the port that was called. Names are used again, and ids
    /// never are.
    pub worker_id: i64,
    /// The name of the Worker.
    pub worker: String,
    /// When the Coordinator took it.
    pub arrived_at: Timestamp,
    /// What was reported.
    pub row: UsageRow,
    /// The name of the Project of the Task. None when the Worker held no Task.
    pub project: Option<String>,
    /// The Task the Worker held at the time of the request.
    pub task: Option<TaskId>,
    /// The name of the Repository the Worker was made for.
    pub repository: Option<String>,
    /// What the request went on, by the Moves there are now.
    pub spent_on: SpentOn,
    /// The version of `brig-worker` the Worker had when it was given the Task, or has when it held
    /// none.
    pub brig_worker_version: String,
    /// The hash of the `brig-worker` kit it had then.
    pub kit_hash: String,
}

/// What a Task's requests add up to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaskUsage {
    /// What they add up to under each Claim there was, oldest first.
    pub claims: Vec<UsageUnderClaim>,
}

impl TaskUsage {
    /// What every line of every Claim adds up to.
    #[must_use]
    pub fn total(&self) -> Spent {
        let lines = self.claims.iter().flat_map(|claim| claim.usage.lines());
        let mut total = Spent::default();
        for line in lines {
            total += &line.spent();
        }
        total
    }
}

/// What a Worker used while it held a Task.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UsageUnderClaim {
    /// The id of the Worker. Names are used again, and ids never are.
    pub worker_id: i64,
    /// The name of the Worker.
    pub worker: String,
    /// The version of `brig-worker` the Worker had when it was given the Task.
    pub brig_worker_version: String,
    /// The hash of the `brig-worker` kit it had then.
    pub kit_hash: String,
    /// The Claim and its Usage by Stage.
    pub usage: UsageOfClaim,
    /// The times when the Coordinator was down, oldest first.
    pub missed: Vec<MissedUsage>,
}

/// The requests of one Worker that were reported and not taken, for one reason.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DroppedUsage {
    /// The id of the Worker.
    pub worker_id: i64,
    /// The name of the Worker.
    pub worker: String,
    /// The field that failed, as Claude Code calls it, or `usage_rows_per_hour` when the Worker had
    /// as many rows in the hour as it may.
    pub failed: String,
    /// How many there were.
    pub count: u64,
    /// When the first was.
    pub first_at: Timestamp,
    /// When the last was.
    pub last_at: Timestamp,
}

impl Coordinator {
    /// Keeps what a Worker reported at `arrived_at`. A request it reported before is not kept again.
    /// Nothing else changes: this is no check-in, and only who follows the Usage of a Task it is
    /// about is told, which is not through [`updates`](Self::updates).
    pub async fn add_usage(
        &self,
        worker: i64,
        usage: &Usage,
        arrived_at: Timestamp,
    ) -> Result<(), StoreError> {
        let most = self.config.usage_rows_per_hour;
        let added = self.store.add_usage(worker, usage, arrived_at, most).await;
        if let Err(error) = self.tell_of_usage(worker, usage).await {
            let error: &dyn Error = &error;
            tracing::warn!(
                error,
                worker,
                "could not tell the board of a Worker's Usage"
            );
        }
        for failed in added? {
            tracing::warn!(worker, failed, "began to drop some of a Worker's Usage");
        }
        Ok(())
    }

    async fn tell_of_usage(&self, worker: i64, usage: &Usage) -> Result<(), StoreError> {
        let began = || usage.rows.iter().map(UsageRow::began_at);
        let Some((first, last)) = began().min().zip(began().max()) else {
            return Ok(());
        };
        let followed = &self.feed.usage;
        if followed.is_empty() {
            return Ok(());
        }
        for task in self.store.tasks_held_within(worker, first, last).await? {
            followed.may_have_changed(task);
        }
        Ok(())
    }

    /// At most 1,000 of the rows a filter leaves, in the order they came in.
    pub async fn usage(&self, filter: &UsageFilter) -> Result<Vec<RecordedUsage>, ReadError> {
        self.store.usage(filter).await
    }

    /// What a Task's requests add up to, by Stage and Change.
    pub async fn task_usage(&self, task: TaskId) -> Result<TaskUsage, ReadError> {
        self.store.task_usage(task).await
    }

    /// What was reported and not taken, by the id of the Worker and then by what failed. A filter
    /// leaves out what came in wholly before its `since` and what Workers sent that never held a Task
    /// it is about, and nothing else: a request can come in after the time it was made at, and each
    /// count is of all there ever were.
    pub async fn dropped_usage(
        &self,
        filter: &UsageFilter,
    ) -> Result<Vec<DroppedUsage>, StoreError> {
        self.store.dropped_usage(filter).await
    }
}

pub struct UsageDoor {
    coordinator: Arc<Coordinator>,
    worker: i64,
    one_at_a_time: Arc<Mutex<()>>,
}

impl UsageDoor {
    pub fn new(coordinator: Arc<Coordinator>, port: &WorkerPort) -> Self {
        Self {
            coordinator,
            worker: port.worker,
            one_at_a_time: Arc::default(),
        }
    }
}

#[tonic::async_trait]
#[deny(clippy::missing_trait_methods)]
impl LogsService for UsageDoor {
    async fn export(
        &self,
        request: Request<UnreadExport>,
    ) -> Result<Response<ExportLogsServiceResponse>, Status> {
        let export = request.into_inner();
        let (coordinator, worker) = (Arc::clone(&self.coordinator), self.worker);
        let is_confirmed = coordinator.store.is_confirmed(worker).await;
        if !is_confirmed.map_err(failed)? {
            return Err(RefusalReason::WorkerPending.status());
        }
        let turn = Arc::clone(&self.one_at_a_time).lock_owned();
        to_its_end(async move {
            let _turn = turn.await;
            let arrived_at = coordinator.clock.now();
            let read = spawn_blocking(move || Usage::read(&export, arrived_at)).await;
            let usage = read.map_err(|_| RefusalReason::CoordinatorFailed.status())??;
            let added = coordinator.add_usage(worker, &usage, arrived_at).await;
            added.map_err(failed)
        })
        .await?;
        Ok(Response::new(ExportLogsServiceResponse::default()))
    }
}

fn failed(error: StoreError) -> Status {
    let error: Box<dyn Error> = error.into();
    tracing::error!(error, "a Worker's Usage could not be kept");
    RefusalReason::CoordinatorFailed.status()
}

#[cfg(test)]
mod tests {
    use std::fs::{self, File};
    use std::time::Duration;

    use brig_domain::{
        AttachmentLabel, Move, ProjectName, RefusalRowKind, TaskFilter, UsagePlace, WorkerRemoval,
    };
    use brig_proto::host::Priority;
    use brig_proto::otlp::any_value::Value;
    use brig_proto::otlp::logs_service_client::LogsServiceClient;
    use brig_proto::otlp::{
        AnyValue, ExportLogsServiceRequest, KeyValue, LogRecord, ResourceLogs, ScopeLogs,
    };
    use brig_proto::worker::Refusal;
    use tokio::task::JoinSet;
    use tonic::Code;
    use tonic::metadata::MetadataValue;
    use tonic::service::Interceptor;
    use tonic::service::interceptor::InterceptedService;
    use tonic::transport::{Channel, Endpoint};

    use super::*;
    use crate::attachments::tests::attach;
    use crate::claims::tests::{add, execute, live, made, next, served, start};
    use crate::random_calls::stored::{Rows, Tables};
    use crate::server::tests::{Served, new_worker};
    use crate::waiting::tests::say_stuck;
    use crate::{Clock, ClockHands, Config, Door, Registration};

    const NOW: Timestamp = Timestamp::constant(1_000_000, 0);
    const MINUTE: Duration = Duration::from_secs(60);
    const EMAIL: &str = "operator@never-kept.example";

    fn text(key: &str, value: &str) -> KeyValue {
        attribute(key, Value::StringValue(value.into()))
    }

    fn attribute(key: &str, value: Value) -> KeyValue {
        KeyValue {
            key: key.into(),
            value: Some(AnyValue { value: Some(value) }),
            ..Default::default()
        }
    }

    fn request(id: &str) -> LogRecord {
        let mut attributes = vec![text("user.email", EMAIL), text("request_id", id)];
        for key in ["session.id", "model", "speed", "query_source"] {
            attributes.push(text(key, key));
        }
        for key in [
            "input_tokens",
            "output_tokens",
            "cache_read_tokens",
            "cache_creation_tokens",
            "duration_ms",
            "cost_usd_micros",
        ] {
            attributes.push(attribute(key, Value::IntValue(1)));
        }
        event("claude_code.api_request", attributes)
    }

    fn event(name: &str, attributes: Vec<KeyValue>) -> LogRecord {
        LogRecord {
            time_unix_nano: 999_999_000_000_000,
            body: Some(AnyValue {
                value: Some(Value::StringValue(name.into())),
            }),
            attributes,
            ..Default::default()
        }
    }

    fn export(log_records: Vec<LogRecord>) -> ExportLogsServiceRequest {
        ExportLogsServiceRequest {
            resource_logs: vec![ResourceLogs {
                scope_logs: vec![ScopeLogs {
                    log_records,
                    ..Default::default()
                }],
                ..Default::default()
            }],
        }
    }

    fn export_of(ids: impl IntoIterator<Item = impl AsRef<str>>) -> ExportLogsServiceRequest {
        export(ids.into_iter().map(|id| request(id.as_ref())).collect())
    }

    async fn register(served: &Served, name: &str) -> Registration {
        let coordinator = &served.coordinator;
        let registered = coordinator.register_worker(new_worker(name), Door::Socket);
        let registered = registered.await.unwrap();
        let confirmed = coordinator.confirm_worker(&registered.name, Door::Socket);
        confirmed.await.unwrap();
        registered
    }

    async fn client(
        of: &Registration,
    ) -> LogsServiceClient<InterceptedService<Channel, impl Interceptor + Clone + use<>>> {
        let address = format!("http://127.0.0.1:{}", of.port);
        let channel = Endpoint::from_shared(address).unwrap();
        let channel = channel.connect().await.unwrap();
        let token: MetadataValue<_> = format!("Bearer {}", of.token.as_str()).parse().unwrap();
        LogsServiceClient::with_interceptor(channel, move |mut request: Request<()>| {
            let metadata = request.metadata_mut();
            metadata.insert("authorization", token.clone());
            Ok(request)
        })
    }

    async fn send(to: &Registration, export: ExportLogsServiceRequest) -> Result<(), Status> {
        let answer = client(to).await.export(export).await?.into_inner();
        assert_eq!(answer, ExportLogsServiceResponse::default());
        Ok(())
    }

    async fn ids(served: &Served) -> Vec<(String, String)> {
        let rows = served.coordinator.usage(&UsageFilter::default()).await;
        let rows = rows.unwrap().into_iter();
        rows.map(|kept| (kept.worker, kept.row.request_id))
            .collect()
    }

    async fn ids_of_ada(served: &Served) -> Vec<String> {
        let ids = ids(served).await.into_iter();
        ids.map(|(worker, id)| {
            assert_eq!(worker, "ada");
            id
        })
        .collect()
    }

    async fn dropped(served: &Served) -> Vec<(String, u64)> {
        let dropped = served
            .coordinator
            .dropped_usage(&UsageFilter::default())
            .await
            .unwrap();
        let dropped = dropped.into_iter();
        dropped.map(|it| (it.failed, it.count)).collect()
    }

    async fn served_at_now(usage_rows_per_hour: u32) -> (ClockHands, Served) {
        let (time, clock) = Clock::set_at(NOW);
        let config = Config {
            usage_rows_per_hour,
            ..Config::default()
        };
        (time, Served::configured(clock, config).await)
    }

    #[tokio::test]
    async fn a_worker_with_no_task_sends_usage_and_it_is_kept_with_when_it_came() {
        let (_time, served) = served_at_now(20_000).await;
        let ada = register(&served, "ada").await;
        let mut early = request("req_2");
        early.time_unix_nano = 2_000_000_000_000_000;
        let prompt = event("claude_code.user_prompt", vec![text("prompt", "secret")]);
        let sent = export(vec![prompt, request("req_1"), early]);
        send(&ada, sent).await.unwrap();
        let row = |id: &str, requested_at| UsageRow {
            requested_at,
            session_id: "session.id".into(),
            request_id: id.into(),
            model: "model".into(),
            effort: None,
            speed: "speed".into(),
            source: "query_source".into(),
            skill_name: None,
            agent_name: None,
            input_tokens: 1,
            output_tokens: 1,
            cache_read_tokens: 1,
            cache_write_tokens: 1,
            duration_ms: 1,
            estimate_usd_micros: 1,
        };
        let kept = |id, row| RecordedUsage {
            id,
            worker_id: ada.worker,
            worker: "ada".into(),
            arrived_at: NOW,
            row,
            project: None,
            task: None,
            repository: None,
            spent_on: SpentOn::bucket(UsagePlace::NoTaskHeld),
            brig_worker_version: "0.1.0".into(),
            kit_hash: "c0ffee".into(),
        };
        let expected = [
            kept(1, row("req_1", Timestamp::constant(999_999, 0))),
            kept(2, row("req_2", NOW)),
        ];
        let all = served.coordinator.usage(&UsageFilter::default()).await;
        assert_eq!(all.unwrap(), expected);
        assert_eq!(dropped(&served).await, []);
        assert_eq!(served.coordinator.refusals().await.unwrap(), []);
    }

    #[tokio::test]
    async fn a_request_id_counts_once_for_each_worker() {
        let (_time, served) = served_at_now(20_000).await;
        let ada = register(&served, "ada").await;
        let grace = register(&served, "grace").await;
        let mut again = request("a");
        again.attributes[2] = text("session.id", "another");
        let sent = export(vec![request("a"), again.clone(), request("b")]);
        send(&ada, sent).await.unwrap();
        send(&ada, export(vec![again.clone()])).await.unwrap();
        send(&grace, export_of(["b"])).await.unwrap();
        let served = served.restart_with(Clock::set_at(NOW).1, async || {}).await;
        send(&ada, export(vec![again, request("c")])).await.unwrap();
        let expected = [("ada", "a"), ("ada", "b"), ("grace", "b"), ("ada", "c")];
        let expected = expected.map(|(worker, id)| (worker.to_owned(), id.to_owned()));
        assert_eq!(ids(&served).await, expected);
        let kept = served.coordinator.usage(&UsageFilter::default()).await;
        assert_eq!(kept.unwrap()[0].row.session_id, "session.id");
        assert_eq!(dropped(&served).await, []);
    }

    #[tokio::test]
    async fn a_worker_has_no_more_rows_in_any_hour_than_it_may() {
        let (time, served) = served_at_now(3).await;
        let ada = register(&served, "ada").await;
        let grace = register(&served, "grace").await;
        send(&ada, export_of(["a", "b"])).await.unwrap();
        time.pass(30 * MINUTE);
        let more = export_of(["a", "a", "c", "a", "d", "e"]);
        send(&ada, more).await.unwrap();
        assert_eq!(ids_of_ada(&served).await, ["a", "b", "c"]);
        let of_the_hour = |count| [("usage_rows_per_hour".to_owned(), count)];
        assert_eq!(dropped(&served).await, of_the_hour(2));

        time.pass(29 * MINUTE + Duration::from_millis(59_999));
        send(&ada, export_of(["f"])).await.unwrap();
        assert_eq!(ids_of_ada(&served).await, ["a", "b", "c"]);
        time.pass(Duration::from_millis(1));
        send(&ada, export_of(["g", "h", "i"])).await.unwrap();
        assert_eq!(ids_of_ada(&served).await, ["a", "b", "c", "g", "h"]);
        assert_eq!(dropped(&served).await, of_the_hour(4));
        send(&grace, export_of(["a"])).await.unwrap();
        assert_eq!(ids(&served).await.len(), 6);

        time.correct(NOW - 100 * MINUTE);
        send(&ada, export_of(["j"])).await.unwrap();
        assert_eq!(ids(&served).await.len(), 7);
    }

    #[tokio::test]
    async fn what_is_dropped_is_counted_under_what_failed_and_the_export_still_succeeds() {
        let (time, served) = served_at_now(20_000).await;
        let ada = register(&served, "ada").await;
        let bad = |key: &str, value| {
            let mut bad = request("bad");
            let mut attributes = bad.attributes.iter_mut();
            let found = attributes.find(|attribute| attribute.key == key).unwrap();
            *found = attribute(key, value);
            bad
        };
        let email = || bad("model", Value::StringValue(EMAIL.into()));
        let negative = || bad("output_tokens", Value::IntValue(-1));
        let sent = export(vec![email(), request("a"), negative(), email()]);
        send(&ada, sent).await.unwrap();
        time.pass(MINUTE);
        send(&ada, export(vec![email()])).await.unwrap();
        assert_eq!(ids_of_ada(&served).await, ["a"]);
        let row = |failed: &str, count, last_at| DroppedUsage {
            worker_id: ada.worker,
            worker: "ada".into(),
            failed: failed.into(),
            count,
            first_at: NOW,
            last_at,
        };
        let expected = [row("model", 3, NOW + MINUTE), row("output_tokens", 1, NOW)];
        let coordinator = &served.coordinator;
        let dropped = async |since, until| {
            let filter = UsageFilter {
                since,
                until,
                ..UsageFilter::default()
            };
            coordinator.dropped_usage(&filter).await.unwrap()
        };
        assert_eq!(dropped(None, None).await, expected);
        assert_eq!(dropped(Some(NOW), Some(NOW + MINUTE)).await, expected);
        assert_eq!(dropped(Some(NOW + MINUTE), None).await, expected[..1]);
        assert_eq!(dropped(None, Some(NOW)).await, expected);
        assert_eq!(served.coordinator.refusals().await.unwrap(), []);
    }

    async fn changed(served: &Served, tables: &Tables, before: &Rows) -> Vec<String> {
        let after = tables.rows(served.coordinator.store.pool()).await;
        let differences = tables.differences(before, &after);
        let names = differences.iter().map(|it| it.table.to_owned());
        names.collect()
    }

    #[tokio::test]
    async fn an_export_is_no_check_in_and_changes_nothing_but_usage() {
        let (time, served) = served_at_now(20_000).await;
        let coordinator = &served.coordinator;
        let ada = register(&served, "ada").await;
        let web = "web".parse().unwrap();
        coordinator
            .create_project(&web, Door::Socket)
            .await
            .unwrap();
        add(coordinator, "web", Priority::Normal, &[]).await;
        next(coordinator, ada.worker).await.unwrap();
        let is_silent = async || {
            let tasks = coordinator.tasks(&TaskFilter::default()).await.unwrap();
            tasks[0].claim.as_ref().unwrap().is_worker_silent
        };
        time.pass(14 * MINUTE);
        let pool = coordinator.store.pool();
        let tables = Tables::of(pool).await;
        let before = tables.rows(pool).await;
        let prompt = event("claude_code.user_prompt", vec![]);
        send(&ada, export(vec![prompt])).await.unwrap();
        send(&ada, export(vec![])).await.unwrap();
        assert_eq!(changed(&served, &tables, &before).await, [""; 0]);

        let bad = event("claude_code.api_request", vec![]);
        send(&ada, export(vec![request("a"), bad])).await.unwrap();
        let expected = ["dropped_usage", "usage_rows"];
        assert_eq!(changed(&served, &tables, &before).await, expected);
        assert!(!is_silent().await);
        time.pass(MINUTE);
        send(&ada, export_of(["b"])).await.unwrap();
        assert!(is_silent().await);
    }

    #[tokio::test]
    async fn exports_at_once_are_kept_one_after_the_other() {
        let (_time, served) = served_at_now(15).await;
        let ada = register(&served, "ada").await;
        let client = client(&ada).await;
        let pool = served.coordinator.store.pool();
        let holds_up_every_write = pool.begin_with("BEGIN IMMEDIATE").await.unwrap();
        let mut exports = JoinSet::new();
        for export in 0..8 {
            let mut client = client.clone();
            exports.spawn(async move {
                let ids = (export..export + 20).map(|id: i32| id.to_string());
                client.export(export_of(ids)).await.unwrap();
            });
        }
        Clock::system().sleep(Duration::from_millis(50)).await;
        drop(holds_up_every_write);
        exports.join_all().await;
        let mut kept = ids_of_ada(&served).await;
        assert_eq!(kept.len(), 15);
        kept.sort_unstable();
        kept.dedup();
        assert_eq!(kept.len(), 15);
    }

    #[tokio::test]
    async fn a_pending_workers_export_is_refused() {
        let (_time, served) = served_at_now(20_000).await;
        let coordinator = &served.coordinator;
        let pending = coordinator.register_worker(new_worker("ada"), Door::Socket);
        let pending = pending.await.unwrap();
        let refused = send(&pending, export_of(["a"])).await.unwrap_err();
        let reason = Refusal::from_status(&refused).unwrap().reason();
        assert_eq!(reason, RefusalReason::WorkerPending);
        assert_eq!(ids(&served).await, []);
        let rows = coordinator.refusals().await.unwrap();
        assert_eq!(rows[0].call.as_deref(), Some("Export"));
        let confirmed = coordinator.confirm_worker(&pending.name, Door::Socket);
        confirmed.await.unwrap();
        send(&pending, export_of(["a"])).await.unwrap();
        assert_eq!(ids_of_ada(&served).await, ["a"]);
    }

    #[tokio::test]
    async fn a_repeated_export_waits_for_no_other_write_and_makes_none_wait() {
        let (_time, served) = served_at_now(2).await;
        let ada = register(&served, "ada").await;
        send(&ada, export_of(["a", "b"])).await.unwrap();
        let pool = served.coordinator.store.pool();
        let holds_up_every_write = pool.begin_with("BEGIN IMMEDIATE").await.unwrap();
        send(&ada, export_of(["a", "b", "a"])).await.unwrap();
        drop(holds_up_every_write);
        assert_eq!(dropped(&served).await, []);
    }

    #[tokio::test]
    async fn an_export_cut_off_part_way_can_be_sent_again_and_nothing_counts_twice() {
        let (_time, served) = served_at_now(300).await;
        let coordinator = &served.coordinator;
        let ada = register(&served, "ada").await;
        let sent = || {
            let bad = event("claude_code.api_request", vec![]);
            let requests = (0..310).map(|id| request(&id.to_string()));
            export(requests.chain([bad]).collect())
        };
        let cut_off = "CREATE TRIGGER cut_off BEFORE INSERT ON usage_rows
            WHEN NEW.request_id = '250' BEGIN SELECT raise(ABORT, 'cut off'); END";
        execute(coordinator, cut_off).await;
        let directory = tempfile::tempdir().unwrap();
        let log = directory.path().join("log");
        let logged = tracing_subscriber::fmt()
            .with_ansi(false)
            .with_writer(File::create(&log).unwrap());
        let logs = tracing::subscriber::set_default(logged.finish());
        let refused = send(&ada, sent()).await.unwrap_err();
        drop(logs);
        let log = fs::read_to_string(log).unwrap();
        assert!(log.contains("lost=100 not_counted=11"), "{log}");
        assert_eq!(refused.code(), Code::Internal);
        assert!(!ids(&served).await.is_empty(), "some were kept before it");
        assert_eq!(dropped(&served).await, []);
        execute(coordinator, "DROP TRIGGER cut_off").await;
        send(&ada, sent()).await.unwrap();
        let expected: Vec<_> = (0..300).map(|id| id.to_string()).collect();
        assert_eq!(ids_of_ada(&served).await, expected);
        let counts = [("session.id", 1), ("usage_rows_per_hour", 10)];
        let counts = counts.map(|(failed, count)| (failed.to_owned(), count));
        assert_eq!(dropped(&served).await, counts);
    }

    #[tokio::test]
    async fn a_database_that_fails_is_the_coordinators_fault() {
        let (_time, served) = served_at_now(20_000).await;
        let coordinator = &served.coordinator;
        let ada = register(&served, "ada").await;
        execute(coordinator, "ALTER TABLE usage_rows RENAME TO elsewhere").await;
        let refused = send(&ada, export_of(["a"])).await.unwrap_err();
        assert_eq!(refused.code(), Code::Internal);
        assert!(!format!("{refused:?}").contains("never-kept"));
        let rows = coordinator.refusals().await.unwrap();
        let rows: Vec<_> = rows.iter().map(|row| (row.kind, &row.call)).collect();
        let call = Some("Export".to_owned());
        assert_eq!(rows, [(RefusalRowKind::CoordinatorsFault, &call)]);
    }

    #[tokio::test]
    async fn pages_follow_each_other_while_rows_come_in() {
        let (_time, served) = served_at_now(20_000).await;
        let coordinator = &served.coordinator;
        let ada = register(&served, "ada").await;
        let sent = |ids: std::ops::Range<u32>| export_of(ids.map(|id| id.to_string()));
        send(&ada, sent(0..1_500)).await.unwrap();
        let mut filter = UsageFilter::default();
        let mut listed = vec![];
        let mut sizes = vec![];
        for come_in in [1_500..2_000, 2_000..2_001, 0..0, 0..0] {
            let page = coordinator.usage(&filter).await.unwrap();
            filter.after = page.last().map(|last| last.id).or(filter.after);
            sizes.push(page.len());
            listed.extend(page.into_iter().map(|kept| kept.row.request_id));
            send(&ada, sent(come_in)).await.unwrap();
        }
        assert_eq!(sizes, [1_000, 1_000, 1, 0]);
        let expected: Vec<_> = (0..2_001).map(|id| id.to_string()).collect();
        assert_eq!(listed, expected);
    }

    #[tokio::test]
    async fn a_filter_goes_by_the_time_of_the_request() {
        let (_time, served) = served_at_now(20_000).await;
        let ada = register(&served, "ada").await;
        let at = |second: u64| LogRecord {
            time_unix_nano: second * 1_000_000_000,
            ..request(&second.to_string())
        };
        send(&ada, export([30, 10, 20].map(at).into()))
            .await
            .unwrap();
        let time = |second| Some(Timestamp::constant(second, 0));
        for (after, since, until, expected) in [
            (None, time(10), time(30), &["10", "20"][..]),
            (None, time(20), None, &["30", "20"]),
            (None, None, time(20), &["10"]),
            (Some(1), None, None, &["10", "20"]),
            (Some(2), time(11), time(31), &["20"]),
            (None, time(30), time(30), &[]),
        ] {
            let filter = UsageFilter {
                after,
                since,
                until,
                ..UsageFilter::default()
            };
            let rows = served.coordinator.usage(&filter).await.unwrap();
            let ids: Vec<_> = rows.iter().map(|kept| &kept.row.request_id).collect();
            assert_eq!(ids, expected, "{filter:?}");
        }
    }

    #[tokio::test]
    async fn a_removed_workers_rows_stay() {
        let (_time, served) = served_at_now(20_000).await;
        let coordinator = &served.coordinator;
        let first = register(&served, "ada").await;
        send(&first, export_of(["a"])).await.unwrap();
        let removal = WorkerRemoval {
            name: "ada".parse().unwrap(),
            id: None,
            is_forced: false,
        };
        let removed = coordinator.remove_worker(removal, Door::Socket);
        removed.await.unwrap();
        coordinator.free_worker_name(first.worker).await.unwrap();
        let second = register(&served, "ada").await;
        send(&second, export_of(["a"])).await.unwrap();
        let rows = coordinator.usage(&UsageFilter::default()).await.unwrap();
        let workers: Vec<_> = rows.iter().map(|kept| kept.worker_id).collect();
        assert_eq!(workers, [first.worker, second.worker]);
    }

    fn used(id: &str, requested_at: Timestamp) -> UsageRow {
        UsageRow {
            requested_at,
            session_id: "session".into(),
            request_id: id.into(),
            model: "model".into(),
            effort: None,
            speed: "normal".into(),
            source: "repl_main_thread".into(),
            skill_name: None,
            agent_name: None,
            input_tokens: 1,
            output_tokens: 1,
            cache_read_tokens: 1,
            cache_write_tokens: 1,
            duration_ms: 1,
            estimate_usd_micros: 1,
        }
    }

    async fn places(served: &Served) -> Vec<(String, Option<i64>, UsagePlace)> {
        let rows = served.coordinator.usage(&UsageFilter::default()).await;
        let rows = rows.unwrap().into_iter();
        rows.map(|kept| {
            let task = kept.task.map(|task| task.0);
            (kept.row.request_id, task, kept.spent_on.place)
        })
        .collect()
    }

    #[tokio::test]
    async fn being_stuck_or_making_a_move_again_ends_no_stage() {
        let (time, clock) = Clock::set_at(NOW);
        let served = served(clock).await;
        let coordinator = &served.coordinator;
        let ada = live(coordinator, "ada").await;
        add(coordinator, "web", Priority::Normal, &[]).await;
        let task = start(coordinator, ada).await;
        let label = AttachmentLabel::Plan;
        let plan = attach(coordinator, ada, task, label, "- Look").await;
        let plan = made(Move::Plan, task, plan.unwrap());
        time.pass(MINUTE);
        coordinator.make_move(ada, plan.clone()).await.unwrap();
        time.pass(MINUTE);
        say_stuck(coordinator, ada, task, "Where?").await.unwrap();
        time.pass(MINUTE);
        coordinator.make_move(ada, plan).await.unwrap();
        time.pass(MINUTE);
        let label = AttachmentLabel::Report;
        let report = attach(coordinator, ada, task, label, "- There").await;
        let report = made(Move::Report, task, report.unwrap());
        coordinator.make_move(ada, report).await.unwrap();
        let half = Duration::from_secs(30);
        let rows = ["plan", "before", "stuck", "after", "ended"];
        let rows = (0..)
            .zip(rows)
            .map(|(minute, id)| used(id, NOW + minute * MINUTE + half));
        let took_the_task = UsageRow {
            duration_ms: 20_000,
            ..used("took the Task", NOW + half / 3)
        };
        let reported = UsageRow {
            duration_ms: 2_000,
            ..used("reported", NOW + 4 * MINUTE + half / 30)
        };
        let usage = Usage {
            rows: rows.chain([took_the_task, reported]).collect(),
            ..Usage::default()
        };
        coordinator
            .add_usage(ada, &usage, NOW + 5 * MINUTE)
            .await
            .unwrap();
        let held = Some(task);
        let expected = [
            ("plan", held, UsagePlace::Plan),
            ("before", held, UsagePlace::Report),
            ("stuck", held, UsagePlace::Report),
            ("after", held, UsagePlace::Report),
            ("ended", None, UsagePlace::NoTaskHeld),
            ("took the Task", None, UsagePlace::NoTaskHeld),
            ("reported", held, UsagePlace::Report),
        ];
        let expected = expected.map(|(id, task, place)| (id.to_owned(), task, place));
        assert_eq!(places(&served).await, expected);
        let usage = coordinator.task_usage(TaskId(task)).await.unwrap();
        assert_eq!(usage.total().requests, 5);
    }

    #[tokio::test]
    async fn a_filter_gives_full_pages_of_what_was_asked_for_and_no_row_twice() {
        let served = served(Clock::set_at(NOW).1).await;
        let coordinator = &served.coordinator;
        for name in ["ada", "grace", "joan"] {
            live(coordinator, name).await;
        }
        for project in ["web", "api", "web"] {
            add(coordinator, project, Priority::Normal, &[]).await;
        }
        let claims = "INSERT INTO claims (task_id, worker_id, brig_worker_version, kit_hash,
                 claimed_at_ms, ended_at_ms)
             VALUES (1, 1, '1', 'a', 0, 5000), (2, 1, '2', 'b', 5000, 9000),
                 (3, 2, '1', 'a', 0, 9000), (1, 2, '2', 'b', 9000, NULL)";
        execute(coordinator, claims).await;
        let rows = "WITH RECURSIVE numbers (number) AS
                 (SELECT 1 UNION ALL SELECT number + 1 FROM numbers WHERE number < 12000)
             INSERT INTO usage_rows (worker_id, requested_at_ms, arrived_at_ms, session_id,
                 request_id, model, speed, source, input_tokens, output_tokens, cache_read_tokens,
                 cache_write_tokens, duration_ms, estimate_usd_micros)
             SELECT 1 + number % 3, 12001 - number + 700 * (number % 4), 20000, 's', number, 'm',
                 'n', 'q', 1, 1, 1, 1, 700 * (number % 4), 1
             FROM numbers";
        execute(coordinator, rows).await;
        let dropped = "INSERT INTO dropped_usage VALUES (1, 'model', 1, 1, 1),
             (2, 'model', 1, 1, 1), (3, 'model', 1, 1, 1)";
        execute(coordinator, dropped).await;
        let read = async |mut filter: UsageFilter| {
            let (mut pages, mut rows) = (Vec::new(), Vec::new());
            loop {
                let page = coordinator.usage(&filter).await.unwrap();
                let Some(last) = page.last() else {
                    return (pages, rows);
                };
                filter.after = Some(last.id);
                pages.push(page.len());
                rows.extend(page);
            }
        };
        let (pages, all) = read(UsageFilter::default()).await;
        assert_eq!(pages, [1_000; 12]);
        assert!(all.is_sorted_by(|one, next| one.id < next.id));
        let web: ProjectName = "web".parse().unwrap();
        let of_web = UsageFilter {
            project: Some(web.clone()),
            ..UsageFilter::default()
        };
        let of_task = |id| UsageFilter {
            task: Some(TaskId(id)),
            ..UsageFilter::default()
        };
        let in_the_middle = UsageFilter {
            since: Some(Timestamp::from_millisecond(1_000).unwrap()),
            until: Some(Timestamp::from_millisecond(4_000).unwrap()),
            ..of_task(1)
        };
        let of_both = UsageFilter {
            project: Some(web),
            ..of_task(2)
        };
        for (filter, expected, workers) in [
            (of_web, 5_667, vec![1, 2]),
            (of_task(1), 2_668, vec![1, 2]),
            (of_task(2), 1_333, vec![1]),
            (in_the_middle, 875, vec![1, 2]),
            (of_both, 0, vec![]),
        ] {
            let (pages, rows) = read(filter.clone()).await;
            let (last, full) = pages.split_last().unwrap_or((&0, &[]));
            assert!(full.iter().all(|&rows| rows == 1_000), "{pages:?}");
            assert_eq!(full.len() * 1_000 + last, expected, "{filter:?}");
            let mut by_hand = all.clone();
            by_hand.retain(|row| {
                let at = row.row.requested_at;
                filter.task.is_none_or(|task| row.task == Some(task))
                    && filter
                        .project
                        .as_ref()
                        .is_none_or(|project| row.project.as_deref() == Some(project.as_str()))
                    && filter.since.is_none_or(|since| at >= since)
                    && filter.until.is_none_or(|until| at < until)
            });
            assert_eq!(rows, by_hand);
            let filter = UsageFilter {
                since: None,
                ..filter
            };
            let dropped = coordinator.dropped_usage(&filter).await.unwrap();
            let dropped: Vec<_> = dropped.iter().map(|dropped| dropped.worker_id).collect();
            assert_eq!(dropped, workers);
        }
        let of_task_2 = all.iter().find(|row| row.task == Some(TaskId(2))).unwrap();
        assert_eq!(of_task_2.brig_worker_version, "2");
        assert_eq!(of_task_2.kit_hash, "b");
        let usage = coordinator.task_usage(TaskId(1)).await.unwrap();
        assert_eq!(usage.total().requests, 2_668);
    }

    #[tokio::test]
    async fn a_request_under_two_claims_counts_once_and_under_the_same_one_everywhere() {
        let served = served(Clock::set_at(NOW).1).await;
        let coordinator = &served.coordinator;
        let ada = live(coordinator, "ada").await;
        add(coordinator, "web", Priority::Normal, &[]).await;
        let claims = "INSERT INTO claims (id, task_id, worker_id, brig_worker_version, kit_hash,
                 claimed_at_ms, ended_at_ms)
             VALUES (1, 1, 1, 'first', 'a', 900, 2000), (2, 1, 1, 'second', 'a', 100, 1500)";
        execute(coordinator, claims).await;
        let at = |millisecond| Timestamp::from_millisecond(millisecond).unwrap();
        let rows = [("a", 200), ("b", 1_000), ("c", 1_400), ("d", 1_700)];
        let usage = Usage {
            rows: rows.map(|(id, began)| used(id, at(began + 1))).into(),
            ..Usage::default()
        };
        coordinator.add_usage(ada, &usage, NOW).await.unwrap();
        let of_task = UsageFilter {
            task: Some(TaskId(1)),
            ..UsageFilter::default()
        };
        let exported = coordinator.usage(&of_task).await.unwrap();
        let exported = exported.into_iter();
        let exported: Vec<_> = exported
            .map(|kept| (kept.row.request_id, kept.brig_worker_version))
            .collect();
        let expected = [
            ("a", "second"),
            ("b", "first"),
            ("c", "first"),
            ("d", "first"),
        ];
        assert_eq!(exported, expected.map(|(id, by)| (id.into(), by.into())));
        let usage = coordinator.task_usage(TaskId(1)).await.unwrap();
        let counted = usage.claims.iter().map(|claim| {
            let lines = claim.usage.lines().iter();
            lines.map(|line| line.spent().requests).sum::<u64>()
        });
        assert_eq!(counted.collect::<Vec<_>>(), [3, 1]);
    }

    #[tokio::test]
    async fn a_crash_is_missed_from_the_last_sign_of_life_and_a_sleep_is_not_missed() {
        let (time, clock) = Clock::set_at(NOW);
        let served = served(clock).await;
        let coordinator = &served.coordinator;
        let ada = live(coordinator, "ada").await;
        add(coordinator, "web", Priority::Normal, &[]).await;
        let task = start(coordinator, ada).await;
        let store = &coordinator.store;
        let crashed = store.record_start(NOW - MINUTE).await.unwrap();
        store.record_alive(crashed, NOW + MINUTE).await.unwrap();
        store.record_wake(crashed, NOW + 30 * MINUTE).await.unwrap();
        let slept = store.record_start(NOW + 40 * MINUTE).await.unwrap();
        store.record_wake(slept, NOW + 90 * MINUTE).await.unwrap();
        time.pass(100 * MINUTE);
        let usage = coordinator.task_usage(TaskId(task)).await.unwrap();
        let expected = MissedUsage {
            from: NOW + 30 * MINUTE,
            until: NOW + 40 * MINUTE,
            times: 1,
            spent_on: SpentOn::bucket(UsagePlace::NoMoveFollowed),
        };
        assert_eq!(usage.claims[0].missed, [expected]);
    }
}
