use std::error::Error;
use std::sync::Arc;

use brig_domain::{Usage, UsageFilter, UsageRow};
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
use crate::{Coordinator, StoreError};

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
    /// Nothing else changes: this is no check-in and nobody is told.
    pub async fn add_usage(
        &self,
        worker: i64,
        usage: &Usage,
        arrived_at: Timestamp,
    ) -> Result<(), StoreError> {
        let most = self.config.usage_rows_per_hour;
        let first_to_fail = self
            .store
            .add_usage(worker, usage, arrived_at, most)
            .await?;
        for failed in first_to_fail {
            tracing::warn!(worker, failed, "began to drop some of a Worker's Usage");
        }
        Ok(())
    }

    /// At most 1,000 of the rows a filter leaves, in the order they came in.
    pub async fn usage(&self, filter: &UsageFilter) -> Result<Vec<RecordedUsage>, StoreError> {
        self.store.usage(filter).await
    }

    /// What was reported and not taken, by the id of the Worker and then by what failed. A filter
    /// leaves out what came in wholly before its `since`, and nothing else: a request can come in
    /// after the time it was made at, and each count is of all there ever were.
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

    use brig_domain::{RefusalRowKind, TaskFilter, WorkerRemoval};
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
    use crate::claims::tests::{add, execute, next};
    use crate::random_calls::stored::{Rows, Tables};
    use crate::server::tests::{Served, new_worker};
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
                after: None,
                since,
                until,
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
}
