use std::io::{self, Write};
use std::path::Path;
use std::time::Duration;
use std::{env, process};

use anyhow::{Result, bail};
use brig_coordinator::{Clock, Coordinator, Paths};
use brig_domain::{Usage, UsageRow};
use brig_proto::otlp::any_value::Value;
use brig_proto::otlp::{
    AnyValue, ExportLogsServiceRequest, InstrumentationScope, KeyValue, LogRecord, Resource,
    ResourceLogs, ScopeLogs,
};
use jiff::Timestamp;
use tokio::time::sleep;

use crate::scenario::{LiveWorker, build_while_it_runs, live_worker};
use crate::worker::CallingWorker;

pub const NEVER_KEPT: [(&str, &str); 7] = [
    ("user.email", "operator@never-kept.example"),
    ("user.id", "never-kept-user"),
    ("user.account_uuid", "never-kept-account-uuid"),
    ("user.account_id", "never-kept-account"),
    ("organization.id", "never-kept-organisation"),
    ("terminal.type", "never-kept-terminal"),
    ("anthropic.plan", "never-kept-plan"),
];
const API_REQUEST: &str = "claude_code.api_request";
const MINUTE: Duration = Duration::from_secs(60);

pub fn usage(paths: &Paths) -> Result<()> {
    let (_, clock) = Clock::set_at("2026-12-28T12:00:00Z".parse()?);
    build_while_it_runs(paths, clock, async |coordinator| {
        let quota_check = UsageRow {
            effort: None,
            source: "quota_check".into(),
            estimate_usd_micros: 13,
            ..request("req_1", "2026-12-28T10:59:59.999Z".parse()?)
        };
        let by_the_session = request("req_2", "2026-12-28T11:00:00Z".parse()?);
        let of_a_review = UsageRow {
            source: "agent:builtin:Explore".into(),
            skill_name: Some("code-review".into()),
            agent_name: Some("Explore".into()),
            ..request("req_3", "2026-12-28T11:30:00.25Z".parse()?)
        };
        let ada = live_worker(coordinator, "ada", None).await?;
        let grace = live_worker(coordinator, "grace", None).await?;
        add_usage(coordinator, ada.id, vec![quota_check, by_the_session]).await?;
        add_usage(coordinator, grace.id, vec![of_a_review]).await
    })
}

pub async fn add_usage(coordinator: &Coordinator, worker: i64, rows: Vec<UsageRow>) -> Result<()> {
    let latest = rows.iter().map(|row| row.requested_at).max();
    let arrived_at = latest.unwrap_or_default() + MINUTE;
    let usage = Usage {
        rows,
        ..Usage::default()
    };
    Ok(coordinator.add_usage(worker, &usage, arrived_at).await?)
}

pub async fn stand_in_for_claude_codes_exports() -> Result<()> {
    let arguments: Vec<String> = env::args().skip(1).collect();
    let [access, exports, rows, pause_ms, model, skills @ ..] = arguments.as_slice() else {
        bail!("usage: usage-stand-in <access> <exports> <rows> <pause in ms> <model> [<skill>...]");
    };
    let (exports, rows): (u32, u32) = (exports.parse()?, rows.parse()?);
    let pause = Duration::from_millis(pause_ms.parse()?);
    let worker = LiveWorker::with_access(Path::new(access))?;
    let mut worker = CallingWorker::connect(&worker).await?;
    for export in 0..exports {
        let at = Timestamp::now();
        let sent = (0..rows).map(|row| {
            let id = format!("req_{}_{export}_{row}", process::id());
            let number = (export * rows + row).to_string();
            let skill = skills.get(row as usize % skills.len().max(1));
            UsageRow {
                model: model.replace("{}", &number),
                skill_name: skill.map(|skill| skill.replace("{}", &number)),
                duration_ms: 0,
                ..request(&id, at)
            }
        });
        let sent: Vec<_> = sent.collect();
        worker.exports_usage(export_of(&sent)).await?;
        writeln!(io::stdout(), "sent in {:?}", Timestamp::now() - at)?;
        sleep(pause).await;
    }
    Ok(())
}

#[must_use]
pub fn request(id: &str, requested_at: Timestamp) -> UsageRow {
    UsageRow {
        requested_at,
        session_id: "00000000-0000-4000-8000-000000000001".into(),
        request_id: id.into(),
        model: "claude-sonnet-5-6".into(),
        effort: Some("medium".into()),
        speed: "normal".into(),
        source: "repl_main_thread".into(),
        skill_name: None,
        agent_name: None,
        input_tokens: 2,
        output_tokens: 60,
        cache_read_tokens: 20_000,
        cache_write_tokens: 30_000,
        duration_ms: 2_500,
        estimate_usd_micros: 120_000,
    }
}

#[must_use]
pub fn export_of(rows: &[UsageRow]) -> ExportLogsServiceRequest {
    let prompt = event("claude_code.user_prompt", Timestamp::UNIX_EPOCH, vec![]);
    let mut log_records = vec![prompt];
    log_records.extend(rows.iter().map(event_of));
    let scope = InstrumentationScope {
        name: "com.anthropic.claude_code.events".into(),
        ..Default::default()
    };
    ExportLogsServiceRequest {
        resource_logs: vec![ResourceLogs {
            resource: Some(Resource {
                attributes: vec![text("service.name", "claude-code")],
                ..Default::default()
            }),
            scope_logs: vec![ScopeLogs {
                scope: Some(scope),
                log_records,
                ..Default::default()
            }],
            ..Default::default()
        }],
    }
}

fn event_of(row: &UsageRow) -> LogRecord {
    let mut attributes = vec![
        text("session.id", &row.session_id),
        text("request_id", &row.request_id),
        text("model", &row.model),
        text("speed", &row.speed),
        text("query_source", &row.source),
        number("input_tokens", row.input_tokens),
        number("output_tokens", row.output_tokens),
        number("cache_read_tokens", row.cache_read_tokens),
        number("cache_creation_tokens", row.cache_write_tokens),
        number("duration_ms", row.duration_ms),
        number("cost_usd_micros", row.estimate_usd_micros),
    ];
    let given = [
        ("effort", &row.effort),
        ("skill.name", &row.skill_name),
        ("agent.name", &row.agent_name),
    ];
    let given = given.into_iter();
    attributes.extend(given.filter_map(|(key, value)| Some(text(key, value.as_ref()?))));
    event(API_REQUEST, row.requested_at, attributes)
}

fn event(name: &str, at: Timestamp, mut attributes: Vec<KeyValue>) -> LogRecord {
    attributes.extend(NEVER_KEPT.map(|(key, value)| text(key, value)));
    let time = u64::try_from(at.as_nanosecond()).unwrap_or_default();
    LogRecord {
        time_unix_nano: time,
        observed_time_unix_nano: time,
        body: Some(AnyValue {
            value: Some(Value::StringValue(name.into())),
        }),
        attributes,
        ..Default::default()
    }
}

fn text(key: &str, value: &str) -> KeyValue {
    attribute(key, Value::StringValue(value.into()))
}

fn number(key: &str, value: u32) -> KeyValue {
    attribute(key, Value::IntValue(value.into()))
}

fn attribute(key: &str, value: Value) -> KeyValue {
    KeyValue {
        key: key.into(),
        value: Some(AnyValue { value: Some(value) }),
        ..Default::default()
    }
}
