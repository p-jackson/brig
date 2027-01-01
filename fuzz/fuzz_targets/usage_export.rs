#![no_main]

use brig_domain::{Usage, UsageRow};
use brig_proto::UnreadExport;
use brig_proto::otlp::any_value::Value;
use brig_proto::otlp::{AnyValue, ExportLogsServiceRequest, LogRecord};
use jiff::Timestamp;
use libfuzzer_sys::fuzz_target;
use prost::Message;

const ARRIVED_AT: Timestamp = Timestamp::constant(1_798_456_800, 0);
const API_REQUEST: &str = "claude_code.api_request";

fn value<'a>(record: &'a LogRecord, key: &str) -> Result<Option<&'a Value>, ()> {
    let given = record.attributes.iter().filter(|given| given.key == key);
    let mut values = given.filter_map(|given| given.value.as_ref()?.value.as_ref());
    match (values.next(), values.next()) {
        (_, Some(_)) => Err(()),
        (value, None) => Ok(value),
    }
}

fn optional(record: &LogRecord, key: &str) -> Result<Option<String>, ()> {
    let text = match value(record, key)? {
        None => return Ok(None),
        Some(Value::StringValue(text)) => text,
        Some(_) => return Err(()),
    };
    let is_narrow = text
        .chars()
        .all(|each| each.is_ascii_alphanumeric() || "-_.:/[]".contains(each));
    match text.len() {
        0 => Ok(None),
        1..=64 if is_narrow => Ok(Some(text.clone())),
        _ => Err(()),
    }
}

fn text(record: &LogRecord, key: &str) -> Result<String, ()> {
    optional(record, key)?.ok_or(())
}

fn number(record: &LogRecord, key: &str, most: u32) -> Result<u32, ()> {
    match value(record, key)? {
        Some(Value::IntValue(number)) => u32::try_from(*number)
            .ok()
            .filter(|number| *number <= most)
            .ok_or(()),
        _ => Err(()),
    }
}

fn row(record: &LogRecord) -> Result<UsageRow, ()> {
    let at = i64::try_from(record.time_unix_nano / 1_000_000).map_err(drop)?;
    if record.time_unix_nano == 0 {
        return Err(());
    }
    let tokens = |key| number(record, key, 100_000_000);
    Ok(UsageRow {
        requested_at: Timestamp::from_millisecond(at).map_or(ARRIVED_AT, |at| at.min(ARRIVED_AT)),
        session_id: text(record, "session.id")?,
        request_id: text(record, "request_id")?,
        model: text(record, "model")?,
        effort: optional(record, "effort")?,
        speed: text(record, "speed")?,
        source: text(record, "query_source")?,
        skill_name: optional(record, "skill.name")?,
        agent_name: optional(record, "agent.name")?,
        input_tokens: tokens("input_tokens")?,
        output_tokens: tokens("output_tokens")?,
        cache_read_tokens: tokens("cache_read_tokens")?,
        cache_write_tokens: tokens("cache_creation_tokens")?,
        duration_ms: number(record, "duration_ms", 3_600_000)?,
        estimate_usd_micros: number(record, "cost_usd_micros", 1_000_000_000)?,
    })
}

fn is_request(record: &LogRecord) -> bool {
    match &record.body {
        Some(AnyValue {
            value: Some(Value::StringValue(name)),
        }) => name == API_REQUEST,
        _ => record.event_name == API_REQUEST,
    }
}

fuzz_target!(|wire: &[u8]| {
    let usage = Usage::read(&UnreadExport::from(wire.to_vec()), ARRIVED_AT);
    let Ok(decoded) = ExportLogsServiceRequest::decode(wire) else {
        if let Ok(usage) = usage {
            for row in usage.rows {
                assert!(row.requested_at <= ARRIVED_AT && row.request_id.len() <= 64);
            }
        }
        return;
    };
    assert!(usage.is_ok(), "what protobuf reads was refused");
    let Ok(usage) = usage else {
        return;
    };
    let scopes = decoded
        .resource_logs
        .iter()
        .flat_map(|resource| &resource.scope_logs);
    let requests: Vec<_> = scopes
        .flat_map(|scope| &scope.log_records)
        .filter(|record| is_request(record))
        .collect();
    let expected: Vec<_> = requests.iter().flat_map(|record| row(record)).collect();
    assert_eq!(usage.rows, expected);
    let dropped: u64 = usage.dropped.values().sum();
    assert_eq!(usage.rows.len() as u64 + dropped, requests.len() as u64);
});
