use std::collections::BTreeMap;
use std::ops::RangeInclusive;
use std::str;
use std::time::Duration;

use brig_proto::host::ListUsageRequest;
use brig_proto::{Given, NotAnExport, RequestEvent, UnreadExport};
use jiff::Timestamp;

use crate::{Malformed, ProjectName, TaskId};

const LONGEST_LABEL: usize = 64;
const TOKENS: RangeInclusive<u32> = 0..=100_000_000;
const DURATION_MS: RangeInclusive<u32> = 0..=3_600_000;
const ESTIMATE_USD_MICROS: RangeInclusive<u32> = 0..=1_000_000_000;
const NANOSECONDS_IN_A_MILLISECOND: u64 = 1_000_000;

/// What Claude Code says of one request to the model. Every text in it is at most 64 letters,
/// digits and `- _ . : / [ ]`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UsageRow {
    /// When the request ended, and never later than it arrived. In whole milliseconds.
    pub requested_at: Timestamp,
    /// The id of the Session.
    pub session_id: String,
    /// The API's own id of the request.
    pub request_id: String,
    /// The model that answered.
    pub model: String,
    /// The effort level. None when the request had none.
    pub effort: Option<String>,
    /// The speed it ran at.
    pub speed: String,
    /// What in Claude Code made the request.
    pub source: String,
    /// The skill whose turn it was made in, when there was one.
    pub skill_name: Option<String>,
    /// The type of the subagent that made it, when one did.
    pub agent_name: Option<String>,
    /// The input tokens that no cache held.
    pub input_tokens: u32,
    /// The output tokens.
    pub output_tokens: u32,
    /// The input tokens read from the cache.
    pub cache_read_tokens: u32,
    /// The input tokens written to the cache.
    pub cache_write_tokens: u32,
    /// How long the request took, in milliseconds.
    pub duration_ms: u32,
    /// What it would have cost at list price, in millionths of a US dollar.
    pub estimate_usd_micros: u32,
}

impl UsageRow {
    /// When the request began, which is the time that ties it to a Task and a Stage. The calls an
    /// answer makes can run, and end, while the rest of it is still being written, so the request
    /// that made a Move can end after that Move. It always began before.
    #[must_use]
    pub fn began_at(&self) -> Timestamp {
        self.requested_at - Duration::from_millis(self.duration_ms.into())
    }
}

/// What an export said of the requests to the model.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Usage {
    /// The requests that could be taken, in the order they came.
    pub rows: Vec<UsageRow>,
    /// How many could not, under the name of the first of their fields that failed.
    pub dropped: BTreeMap<&'static str, u64>,
}

impl Usage {
    /// Reads an export that came in at `arrived_at`. Of anything it does not take, nothing is kept.
    pub fn read(export: &UnreadExport, arrived_at: Timestamp) -> Result<Self, NotAnExport> {
        let mut usage = Self::default();
        export.read(|event| match row(&event, arrived_at) {
            Ok(row) => usage.rows.push(row),
            Err(Failed(field)) => *usage.dropped.entry(field).or_default() += 1,
        })?;
        Ok(usage)
    }
}

struct Failed(&'static str);

fn row(event: &RequestEvent<'_>, arrived_at: Timestamp) -> Result<UsageRow, Failed> {
    Ok(UsageRow {
        requested_at: time("time_unix_nano", event.time_unix_nano)?.min(arrived_at),
        session_id: label("session.id", event.session_id)?,
        request_id: label("request_id", event.request_id)?,
        model: label("model", event.model)?,
        effort: label_if_given("effort", event.effort)?,
        speed: label("speed", event.speed)?,
        source: label("query_source", event.query_source)?,
        skill_name: label_if_given("skill.name", event.skill_name)?,
        agent_name: label_if_given("agent.name", event.agent_name)?,
        input_tokens: number("input_tokens", event.input_tokens, &TOKENS)?,
        output_tokens: number("output_tokens", event.output_tokens, &TOKENS)?,
        cache_read_tokens: number("cache_read_tokens", event.cache_read_tokens, &TOKENS)?,
        cache_write_tokens: number(
            "cache_creation_tokens",
            event.cache_creation_tokens,
            &TOKENS,
        )?,
        duration_ms: number("duration_ms", event.duration_ms, &DURATION_MS)?,
        estimate_usd_micros: number(
            "cost_usd_micros",
            event.cost_usd_micros,
            &ESTIMATE_USD_MICROS,
        )?,
    })
}

fn time(field: &'static str, nanoseconds: u64) -> Result<Timestamp, Failed> {
    if nanoseconds == 0 {
        return Err(Failed(field));
    }
    i64::try_from(nanoseconds / NANOSECONDS_IN_A_MILLISECOND)
        .ok()
        .and_then(|milliseconds| Timestamp::from_millisecond(milliseconds).ok())
        .ok_or(Failed(field))
}

fn label(field: &'static str, given: Given<'_>) -> Result<String, Failed> {
    label_if_given(field, given)?.ok_or(Failed(field))
}

fn label_if_given(field: &'static str, given: Given<'_>) -> Result<Option<String>, Failed> {
    let text = match given {
        Given::Nothing | Given::Text([]) => return Ok(None),
        Given::Text(text) if text.len() <= LONGEST_LABEL => text,
        _ => return Err(Failed(field)),
    };
    let is_taken = |&byte: &u8| byte.is_ascii_alphanumeric() || b"-_.:/[]".contains(&byte);
    str::from_utf8(text)
        .ok()
        .filter(|_| text.iter().all(is_taken))
        .map(|text| Some(text.to_owned()))
        .ok_or(Failed(field))
}

fn number(
    field: &'static str,
    given: Given<'_>,
    range: &RangeInclusive<u32>,
) -> Result<u32, Failed> {
    match given {
        Given::Number(number) => u32::try_from(number)
            .ok()
            .filter(|number| range.contains(number))
            .ok_or(Failed(field)),
        _ => Err(Failed(field)),
    }
}

/// Which part of the Usage to read. The default is all of it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct UsageFilter {
    /// Leaves out the row with this id and every one before it.
    pub after: Option<i64>,
    /// Leaves out the requests made before this time.
    pub since: Option<Timestamp>,
    /// Leaves out the requests made at this time or later.
    pub until: Option<Timestamp>,
    /// Only the requests made for the Tasks of this Project.
    pub project: Option<ProjectName>,
    /// Only the requests made for this Task.
    pub task: Option<TaskId>,
}

impl TryFrom<ListUsageRequest> for UsageFilter {
    type Error = Malformed;

    fn try_from(request: ListUsageRequest) -> Result<Self, Malformed> {
        let time = |field, milliseconds: Option<i64>| {
            milliseconds
                .map(Timestamp::from_millisecond)
                .transpose()
                .map_err(|_| Malformed::Time { field })
        };
        let project = request
            .project
            .map(|name| ProjectName::from_field("project", &name))
            .transpose()?;
        Ok(Self {
            after: request.after_id,
            since: time("since_ms", request.since_ms)?,
            until: time("until_ms", request.until_ms)?,
            project,
            task: request.task_id.map(TaskId),
        })
    }
}

#[cfg(test)]
mod tests {
    use brig_proto::otlp::any_value::Value;
    use brig_proto::otlp::{
        AnyValue, ExportLogsServiceRequest, KeyValue, LogRecord, ResourceLogs, ScopeLogs,
    };
    use prost::Message;

    use super::*;

    const ARRIVED_AT: Timestamp = Timestamp::constant(1_000, 0);
    const TEXTS: [&str; 8] = [
        "session.id",
        "request_id",
        "model",
        "speed",
        "query_source",
        "effort",
        "skill.name",
        "agent.name",
    ];
    const NEEDED_TEXTS: usize = 5;
    const NUMBERS: [(&str, i64); 6] = [
        ("input_tokens", 100_000_000),
        ("output_tokens", 100_000_000),
        ("cache_read_tokens", 100_000_000),
        ("cache_creation_tokens", 100_000_000),
        ("duration_ms", 3_600_000),
        ("cost_usd_micros", 1_000_000_000),
    ];

    fn text(text: &str) -> Value {
        Value::StringValue(text.into())
    }

    fn whole() -> LogRecord {
        let texts = TEXTS.map(|key| (key, text(key)));
        let numbers = NUMBERS.map(|(key, most)| (key, Value::IntValue(most)));
        let attributes = texts.into_iter().chain(numbers);
        LogRecord {
            time_unix_nano: 999_123_456_789,
            body: Some(AnyValue {
                value: Some(text("claude_code.api_request")),
            }),
            attributes: attributes
                .map(|(key, value)| KeyValue {
                    key: key.into(),
                    value: Some(AnyValue { value: Some(value) }),
                    ..Default::default()
                })
                .collect(),
            ..Default::default()
        }
    }

    fn with(key: &str, value: Option<Value>) -> LogRecord {
        let mut record = whole();
        let mut attributes = record.attributes.iter_mut();
        let attribute = attributes.find(|attribute| attribute.key == key).unwrap();
        attribute.value = Some(AnyValue { value });
        record
    }

    fn read(log_records: Vec<LogRecord>) -> Usage {
        let request = ExportLogsServiceRequest {
            resource_logs: vec![ResourceLogs {
                scope_logs: vec![ScopeLogs {
                    log_records,
                    ..Default::default()
                }],
                ..Default::default()
            }],
        };
        Usage::read(&request.encode_to_vec().into(), ARRIVED_AT).unwrap()
    }

    fn assert_dropped(field: &'static str, value: Option<Value>) {
        let shown = format!("{field} {value:?}");
        let usage = read(vec![with(field, value)]);
        assert_eq!(usage.rows, [], "{shown}");
        assert_eq!(usage.dropped, BTreeMap::from([(field, 1)]), "{shown}");
    }

    #[test]
    fn a_request_becomes_a_row_with_every_field() {
        let expected = UsageRow {
            requested_at: Timestamp::constant(999, 123_000_000),
            session_id: "session.id".into(),
            request_id: "request_id".into(),
            model: "model".into(),
            effort: Some("effort".into()),
            speed: "speed".into(),
            source: "query_source".into(),
            skill_name: Some("skill.name".into()),
            agent_name: Some("agent.name".into()),
            input_tokens: 100_000_000,
            output_tokens: 100_000_000,
            cache_read_tokens: 100_000_000,
            cache_write_tokens: 100_000_000,
            duration_ms: 3_600_000,
            estimate_usd_micros: 1_000_000_000,
        };
        let usage = read(vec![whole()]);
        assert_eq!(usage.rows, [expected]);
        assert_eq!(usage.dropped, BTreeMap::new());
    }

    #[test]
    fn a_text_is_at_most_64_characters_of_the_narrow_set() {
        let all = "ABCXYZabcxyz0189-_.:/[]";
        let longest = "x".repeat(64);
        for field in TEXTS {
            for taken in [all, &longest, "-", "claude-sonnet-5-6[1m]"] {
                let usage = read(vec![with(field, Some(text(taken)))]);
                assert_eq!(usage.rows.len(), 1, "{field} {taken}");
            }
            for refused in [
                &"x".repeat(65),
                "has a space",
                "operator@example.invalid",
                "a\n",
                "a\0",
                "=1",
                "+1",
                "a,b",
                "\"",
                "{}",
                "\\",
                "é",
                "\u{202e}",
            ] {
                assert_dropped(field, Some(text(refused)));
            }
            assert_dropped(field, Some(Value::IntValue(1)));
            assert_dropped(field, Some(Value::BytesValue(b"x".into())));
        }
    }

    #[test]
    fn only_three_texts_may_be_left_out() {
        let (needed, optional) = TEXTS.split_at(NEEDED_TEXTS);
        for nothing in [None, Some(text(""))] {
            for field in needed {
                assert_dropped(field, nothing.clone());
            }
            for field in optional {
                let usage = read(vec![with(field, nothing.clone())]);
                let row = &usage.rows[0];
                let left = [&row.effort, &row.skill_name, &row.agent_name];
                let left = left.into_iter().flatten().collect::<Vec<_>>();
                assert_eq!(left.len(), 2);
                assert!(!left.contains(&&(*field).to_owned()));
            }
        }
    }

    #[test]
    fn a_number_is_a_whole_one_within_its_range() {
        for (field, most) in NUMBERS {
            for taken in [0, 1, most] {
                let usage = read(vec![with(field, Some(Value::IntValue(taken)))]);
                assert_eq!(usage.rows.len(), 1, "{field} {taken}");
            }
            for refused in [
                Value::IntValue(most + 1),
                Value::IntValue(-1),
                Value::IntValue(i64::MIN),
                Value::IntValue(i64::MAX),
                Value::IntValue(1 << 32),
                Value::DoubleValue(1.0),
                Value::DoubleValue(f64::NAN),
                Value::DoubleValue(f64::INFINITY),
                Value::DoubleValue(f64::NEG_INFINITY),
                Value::BoolValue(true),
                text("1"),
            ] {
                assert_dropped(field, Some(refused));
            }
            assert_dropped(field, None);
        }
    }

    #[test]
    fn a_time_is_needed_and_is_never_later_than_the_arrival() {
        for (nanoseconds, expected) in [
            (1, Timestamp::UNIX_EPOCH),
            (1_000_000_000_000, ARRIVED_AT),
            (1_000_001_000_000, ARRIVED_AT),
            (u64::MAX, ARRIVED_AT),
        ] {
            let record = LogRecord {
                time_unix_nano: nanoseconds,
                ..whole()
            };
            assert_eq!(read(vec![record]).rows[0].requested_at, expected);
        }
        let record = LogRecord {
            time_unix_nano: 0,
            ..whole()
        };
        let dropped = BTreeMap::from([("time_unix_nano", 1)]);
        assert_eq!(read(vec![record]).dropped, dropped);
    }

    #[test]
    fn an_attribute_given_twice_drops_the_request_and_no_other_is_lost_with_it() {
        let mut twice = whole();
        twice.attributes.push(twice.attributes[2].clone());
        let bad_model = with("model", Some(text("a b")));
        let bad_number = with("input_tokens", Some(Value::IntValue(-1)));
        let usage = read(vec![twice, whole(), bad_model, bad_number, whole()]);
        assert_eq!(usage.rows.len(), 2);
        let dropped = BTreeMap::from([("model", 2), ("input_tokens", 1)]);
        assert_eq!(usage.dropped, dropped);
    }

    #[test]
    fn nothing_that_is_not_listed_is_in_what_is_read() {
        let mut record = whole();
        let listed = record.attributes.len();
        for key in [
            "user.email",
            "user.account_uuid",
            "organization.id",
            "terminal.type",
        ] {
            record.attributes.push(KeyValue {
                key: key.into(),
                value: Some(AnyValue {
                    value: Some(text("marked")),
                }),
                ..Default::default()
            });
        }
        let taken = read(vec![record.clone()]);
        assert_eq!(taken.rows.len(), 1);
        assert!(!format!("{taken:?}").contains("marked"));
        for attribute in &mut record.attributes[..listed] {
            attribute.value = Some(AnyValue {
                value: Some(text("marked as well")),
            });
        }
        let dropped = read(vec![record]);
        assert_eq!(dropped.rows.len(), 0);
        assert!(!format!("{dropped:?}").contains("marked"));
    }

    #[test]
    fn a_filter_takes_a_name_and_times_there_are() {
        let request = |since_ms, until_ms| ListUsageRequest {
            after_id: Some(3),
            since_ms,
            until_ms,
            project: Some("web".into()),
            task_id: Some(4),
        };
        let filter = UsageFilter {
            after: Some(3),
            since: Some(Timestamp::constant(1, 0)),
            until: None,
            project: Some("web".parse().unwrap()),
            task: Some(TaskId(4)),
        };
        assert_eq!(
            UsageFilter::try_from(request(Some(1_000), None)),
            Ok(filter)
        );
        for (since_ms, until_ms, field) in [
            (Some(i64::MAX), None, "since_ms"),
            (None, Some(i64::MIN), "until_ms"),
        ] {
            let refused = UsageFilter::try_from(request(since_ms, until_ms));
            assert_eq!(refused, Err(Malformed::Time { field }));
        }
        let refused = UsageFilter::try_from(ListUsageRequest {
            project: Some("Not a name".into()),
            ..request(None, None)
        });
        let refused = refused.unwrap_err();
        assert!(matches!(
            refused,
            Malformed::Name {
                field: "project",
                ..
            }
        ));
    }
}
