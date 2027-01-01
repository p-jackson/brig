use std::fmt;

use prost::bytes::Bytes;
use prost::encoding::{DecodeContext, WireType, decode_key, decode_varint, skip_field};
use tonic::Status;

use crate::worker::RefusalReason;

const REQUEST_EVENT: &[u8] = b"claude_code.api_request";

/// An export of OpenTelemetry's logs service as it came in, with nothing decoded.
///
/// It holds the Operator's email and account ids, so printing it says how long it is and no more.
#[derive(Clone, PartialEq, Eq)]
pub struct UnreadExport(Bytes);

/// The bytes are not the protobuf message they should be.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("the export is not a valid protobuf message")]
pub struct NotAnExport;

/// What an attribute of an event holds, as it was sent.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub enum Given<'a> {
    /// The event has no such attribute, or one with no value.
    #[default]
    Nothing,
    /// A text, which may be any bytes.
    Text(&'a [u8]),
    /// A whole number.
    Number(i64),
    /// A value of another type.
    Other,
    /// The event has the attribute more than once.
    Twice,
}

/// What one event says of a request to the model: every attribute that Brig reads, and no other.
///
/// Nothing in it is checked. So it cannot be printed.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub struct RequestEvent<'a> {
    /// The event's own time, in nanoseconds since the Unix epoch. Zero when it has none.
    pub time_unix_nano: u64,
    /// `session.id`
    pub session_id: Given<'a>,
    /// `request_id`
    pub request_id: Given<'a>,
    /// `model`
    pub model: Given<'a>,
    /// `effort`
    pub effort: Given<'a>,
    /// `speed`
    pub speed: Given<'a>,
    /// `query_source`
    pub query_source: Given<'a>,
    /// `skill.name`
    pub skill_name: Given<'a>,
    /// `agent.name`
    pub agent_name: Given<'a>,
    /// `input_tokens`
    pub input_tokens: Given<'a>,
    /// `output_tokens`
    pub output_tokens: Given<'a>,
    /// `cache_read_tokens`
    pub cache_read_tokens: Given<'a>,
    /// `cache_creation_tokens`
    pub cache_creation_tokens: Given<'a>,
    /// `duration_ms`
    pub duration_ms: Given<'a>,
    /// `cost_usd_micros`
    pub cost_usd_micros: Given<'a>,
}

impl<'a> RequestEvent<'a> {
    fn attribute(&mut self, key: &[u8]) -> Option<&mut Given<'a>> {
        Some(match key {
            b"session.id" => &mut self.session_id,
            b"request_id" => &mut self.request_id,
            b"model" => &mut self.model,
            b"effort" => &mut self.effort,
            b"speed" => &mut self.speed,
            b"query_source" => &mut self.query_source,
            b"skill.name" => &mut self.skill_name,
            b"agent.name" => &mut self.agent_name,
            b"input_tokens" => &mut self.input_tokens,
            b"output_tokens" => &mut self.output_tokens,
            b"cache_read_tokens" => &mut self.cache_read_tokens,
            b"cache_creation_tokens" => &mut self.cache_creation_tokens,
            b"duration_ms" => &mut self.duration_ms,
            b"cost_usd_micros" => &mut self.cost_usd_micros,
            _ => return None,
        })
    }
}

impl fmt::Debug for UnreadExport {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "UnreadExport({} bytes)", self.0.len())
    }
}

impl From<Bytes> for UnreadExport {
    fn from(wire: Bytes) -> Self {
        Self(wire)
    }
}

impl From<Vec<u8>> for UnreadExport {
    fn from(wire: Vec<u8>) -> Self {
        Self(wire.into())
    }
}

impl From<NotAnExport> for Status {
    fn from(_: NotAnExport) -> Self {
        RefusalReason::NotProtobuf.status()
    }
}

impl UnreadExport {
    /// Hands over each `claude_code.api_request` event in turn and skips everything else. What was
    /// handed over before an error is part of an export that could not be decoded.
    ///
    /// The export is walked from its start to its end and never into a value that is skipped, so
    /// neither its depth nor the number of things in it costs memory.
    pub fn read<'a>(&'a self, mut take: impl FnMut(RequestEvent<'a>)) -> Result<(), NotAnExport> {
        const RESOURCE_LOGS: u32 = 1;
        const SCOPE_LOGS: u32 = 2;
        const LOG_RECORDS: u32 = 2;
        each_message(&self.0, RESOURCE_LOGS, &mut |of_resource| {
            each_message(of_resource, SCOPE_LOGS, &mut |of_scope| {
                each_message(of_scope, LOG_RECORDS, &mut |record| {
                    if is_of_a_request(record)? {
                        take(request_event(record)?);
                    }
                    Ok(())
                })
            })
        })
    }
}

fn each_message<'a>(
    mut wire: &'a [u8],
    wanted: u32,
    take: &mut impl FnMut(&'a [u8]) -> Result<(), NotAnExport>,
) -> Result<(), NotAnExport> {
    while let Some((tag, value)) = next_field(&mut wire)? {
        if tag == wanted {
            take(value.bytes()?)?;
        }
    }
    Ok(())
}

fn is_of_a_request(mut record: &[u8]) -> Result<bool, NotAnExport> {
    const BODY: u32 = 5;
    const EVENT_NAME: u32 = 12;
    let (mut body, mut event_name) = (Given::Nothing, Given::Nothing);
    while let Some((tag, value)) = next_field(&mut record)? {
        match tag {
            BODY => read_any_value(value.bytes()?, &mut body)?,
            EVENT_NAME => event_name = Given::Text(value.bytes()?),
            _ => {}
        }
    }
    let name = if let Given::Text(_) = body {
        body
    } else {
        event_name
    };
    Ok(name == Given::Text(REQUEST_EVENT))
}

fn request_event(mut record: &[u8]) -> Result<RequestEvent<'_>, NotAnExport> {
    const TIME_UNIX_NANO: u32 = 1;
    const ATTRIBUTES: u32 = 6;
    let mut event = RequestEvent::default();
    while let Some((tag, value)) = next_field(&mut record)? {
        match (tag, value) {
            (TIME_UNIX_NANO, Value::Fixed64(time)) => event.time_unix_nano = time,
            (TIME_UNIX_NANO, _) => return Err(NotAnExport),
            (ATTRIBUTES, value) => read_attribute(value.bytes()?, &mut event)?,
            _ => {}
        }
    }
    Ok(event)
}

fn read_attribute<'a>(
    attribute: &'a [u8],
    event: &mut RequestEvent<'a>,
) -> Result<(), NotAnExport> {
    const KEY: u32 = 1;
    const VALUE: u32 = 2;
    let mut key: &[u8] = &[];
    each_message(attribute, KEY, &mut |last| {
        key = last;
        Ok(())
    })?;
    let Some(before) = event.attribute(key) else {
        return Ok(());
    };
    let mut given = Given::Nothing;
    each_message(attribute, VALUE, &mut |value| {
        read_any_value(value, &mut given)
    })?;
    if *before == Given::Nothing {
        *before = given;
    } else if given != Given::Nothing {
        *before = Given::Twice;
    }
    Ok(())
}

fn read_any_value<'a>(mut wire: &'a [u8], given: &mut Given<'a>) -> Result<(), NotAnExport> {
    const TEXT: u32 = 1;
    const NUMBER: u32 = 3;
    const LAST_TYPE: u32 = 8;
    while let Some((tag, value)) = next_field(&mut wire)? {
        match (tag, value) {
            (TEXT, value) => *given = Given::Text(value.bytes()?),
            (NUMBER, Value::Varint(number)) => *given = Given::Number(number.cast_signed()),
            (NUMBER, _) => return Err(NotAnExport),
            (2..=LAST_TYPE, _) => *given = Given::Other,
            _ => {}
        }
    }
    Ok(())
}

enum Value<'a> {
    Varint(u64),
    Fixed64(u64),
    Bytes(&'a [u8]),
    Skipped,
}

impl<'a> Value<'a> {
    fn bytes(self) -> Result<&'a [u8], NotAnExport> {
        match self {
            Self::Bytes(bytes) => Ok(bytes),
            _ => Err(NotAnExport),
        }
    }
}

fn next_field<'a>(wire: &mut &'a [u8]) -> Result<Option<(u32, Value<'a>)>, NotAnExport> {
    if wire.is_empty() {
        return Ok(None);
    }
    let (tag, wire_type) = decode_key(wire).map_err(|_| NotAnExport)?;
    let value = match wire_type {
        WireType::Varint => Value::Varint(decode_varint(wire).map_err(|_| NotAnExport)?),
        WireType::SixtyFourBit => {
            let (number, rest) = wire.split_first_chunk().ok_or(NotAnExport)?;
            *wire = rest;
            Value::Fixed64(u64::from_le_bytes(*number))
        }
        WireType::LengthDelimited => {
            let length = decode_varint(wire).map_err(|_| NotAnExport)?;
            let length = usize::try_from(length).map_err(|_| NotAnExport)?;
            let (bytes, rest) = wire.split_at_checked(length).ok_or(NotAnExport)?;
            *wire = rest;
            Value::Bytes(bytes)
        }
        WireType::StartGroup | WireType::EndGroup | WireType::ThirtyTwoBit => {
            skip_field(wire_type, tag, wire, DecodeContext::default()).map_err(|_| NotAnExport)?;
            Value::Skipped
        }
    };
    Ok(Some((tag, value)))
}

#[cfg(test)]
mod tests {
    use prost::Message;

    use super::*;
    use crate::otlp::any_value::Value as Any;
    use crate::otlp::{
        AnyValue, ArrayValue, ExportLogsServiceRequest, KeyValue, KeyValueList, LogRecord,
        ResourceLogs, ScopeLogs,
    };

    const NAME: &str = "claude_code.api_request";

    fn any(value: Any) -> AnyValue {
        AnyValue { value: Some(value) }
    }

    fn text(text: &str) -> Any {
        Any::StringValue(text.into())
    }

    fn attribute(key: &str, value: Any) -> KeyValue {
        KeyValue {
            key: key.into(),
            value: Some(any(value)),
            ..Default::default()
        }
    }

    fn record(name: &str, attributes: Vec<KeyValue>) -> LogRecord {
        LogRecord {
            time_unix_nano: 7,
            body: Some(any(text(name))),
            attributes,
            ..Default::default()
        }
    }

    fn export(log_records: Vec<LogRecord>) -> UnreadExport {
        let scope = ScopeLogs {
            log_records,
            ..Default::default()
        };
        let resource = ResourceLogs {
            scope_logs: vec![ScopeLogs::default(), scope],
            ..Default::default()
        };
        let request = ExportLogsServiceRequest {
            resource_logs: vec![resource.clone(), resource],
        };
        request.encode_to_vec().into()
    }

    fn events(export: &UnreadExport) -> Result<Vec<RequestEvent<'_>>, NotAnExport> {
        let mut events = vec![];
        export.read(|event| events.push(event))?;
        Ok(events)
    }

    fn only_event(export: &UnreadExport) -> RequestEvent<'_> {
        let events = events(export).unwrap();
        assert_eq!(events.len(), 2, "one for each resource");
        assert!(events[0] == events[1]);
        events[0]
    }

    fn field(tag: u8, bytes: &[u8]) -> Vec<u8> {
        let mut wire = vec![tag << 3 | 2];
        prost::encoding::encode_varint(bytes.len() as u64, &mut wire);
        wire.extend(bytes);
        wire
    }

    fn of_record(record: &[u8]) -> UnreadExport {
        field(1, &field(2, &field(2, record))).into()
    }

    #[test]
    fn every_listed_attribute_is_read_and_no_other() {
        let texts = [
            "session.id",
            "request_id",
            "model",
            "effort",
            "speed",
            "query_source",
            "skill.name",
            "agent.name",
        ];
        let numbers = [
            "input_tokens",
            "output_tokens",
            "cache_read_tokens",
            "cache_creation_tokens",
            "duration_ms",
            "cost_usd_micros",
        ];
        let mut attributes: Vec<_> = texts.map(|key| attribute(key, text(key))).into();
        attributes.extend(
            (1..)
                .zip(numbers)
                .map(|(n, key)| attribute(key, Any::IntValue(n))),
        );
        for key in [
            "user.email",
            "organization.id",
            "Model",
            "model ",
            "",
            "cost_usd",
        ] {
            attributes.push(attribute(key, text("never read")));
        }
        let export = export(vec![record(NAME, attributes)]);
        let expected = RequestEvent {
            time_unix_nano: 7,
            session_id: Given::Text(b"session.id"),
            request_id: Given::Text(b"request_id"),
            model: Given::Text(b"model"),
            effort: Given::Text(b"effort"),
            speed: Given::Text(b"speed"),
            query_source: Given::Text(b"query_source"),
            skill_name: Given::Text(b"skill.name"),
            agent_name: Given::Text(b"agent.name"),
            input_tokens: Given::Number(1),
            output_tokens: Given::Number(2),
            cache_read_tokens: Given::Number(3),
            cache_creation_tokens: Given::Number(4),
            duration_ms: Given::Number(5),
            cost_usd_micros: Given::Number(6),
        };
        assert!(only_event(&export) == expected);
    }

    #[test]
    fn an_event_of_another_name_is_passed_over() {
        let named = |body: Option<AnyValue>, event_name: &str| LogRecord {
            body,
            event_name: event_name.into(),
            ..Default::default()
        };
        for (record, is_taken) in [
            (named(Some(any(text(NAME))), ""), true),
            (
                named(Some(any(text(NAME))), "claude_code.user_prompt"),
                true,
            ),
            (named(None, NAME), true),
            (named(Some(any(Any::IntValue(1))), NAME), true),
            (
                named(Some(any(text("claude_code.user_prompt"))), NAME),
                false,
            ),
            (
                named(Some(any(text("claude_code.api_request_body"))), ""),
                false,
            ),
            (named(Some(any(text("api_request"))), ""), false),
            (named(None, ""), false),
        ] {
            let export = export(vec![record]);
            assert_eq!(events(&export).unwrap().len(), if is_taken { 2 } else { 0 });
        }
    }

    #[test]
    fn a_value_keeps_its_type_and_an_attribute_given_twice_is_none_of_them() {
        let list = Any::ArrayValue(ArrayValue {
            values: vec![AnyValue::default()],
        });
        let map = Any::KvlistValue(KeyValueList::default());
        for (values, expected) in [
            (vec![], Given::Nothing),
            (vec![Any::IntValue(-1)], Given::Number(-1)),
            (vec![Any::IntValue(i64::MIN)], Given::Number(i64::MIN)),
            (vec![text("")], Given::Text(b"")),
            (vec![Any::DoubleValue(1.0)], Given::Other),
            (vec![Any::DoubleValue(f64::NAN)], Given::Other),
            (vec![Any::BoolValue(true)], Given::Other),
            (vec![Any::BytesValue(b"1".into())], Given::Other),
            (vec![Any::StringValueStrindex(1)], Given::Other),
            (vec![list], Given::Other),
            (vec![map], Given::Other),
            (vec![text("a"), text("a")], Given::Twice),
            (
                vec![Any::IntValue(1), text("a"), Any::IntValue(1)],
                Given::Twice,
            ),
        ] {
            let attributes = values.into_iter().map(|value| attribute("model", value));
            let mut attributes: Vec<_> = attributes.collect();
            attributes.push(KeyValue {
                key: "model".into(),
                ..Default::default()
            });
            let export = export(vec![record(NAME, attributes)]);
            assert!(only_event(&export).model == expected);
        }
    }

    #[test]
    fn a_field_sent_twice_counts_as_protobuf_says() {
        let body = |name: &str| field(5, &field(1, name.as_bytes()));
        let key = |key: &str| field(1, key.as_bytes());
        let value = |value: &str| field(2, &field(1, value.as_bytes()));
        let attribute = [
            value("first"),
            key("effort"),
            key("model"),
            value("last"),
            field(2, &[]),
        ];
        let sent = [body("other"), body(NAME), field(6, &attribute.concat())].concat();
        let decoded = LogRecord::decode(&*sent).unwrap();
        assert_eq!(decoded.attributes[0].key, "model");
        assert_eq!(decoded.attributes[0].value, Some(any(text("last"))));
        let export = of_record(&sent);
        let events = events(&export).unwrap();
        assert!(events[0].model == Given::Text(b"last"));
        assert!(events[0].effort == Given::Nothing);
    }

    #[test]
    fn what_brig_does_not_know_is_skipped_whatever_it_holds() {
        let not_protobuf = b"\xff\xff";
        let group = b"\xa3\x01\xa4\x01";
        let unknown = [
            &field(15, not_protobuf)[..],
            group,
            b"\x7d\x01\x02\x03\x04",
            b"\x78\x01",
        ]
        .concat();
        let in_resource = [&field(1, not_protobuf)[..], &unknown].concat();
        let model = [
            &field(1, b"model")[..],
            &unknown,
            &field(2, &[&field(1, b"m")[..], &unknown].concat()),
        ];
        let private = [field(1, b"user.email"), field(2, not_protobuf)];
        let record = [
            &field(5, &field(1, NAME.as_bytes()))[..],
            &field(6, &private.concat()),
            &unknown,
            &field(6, &model.concat()),
        ];
        let scope = [&unknown[..], &field(2, &record.concat())].concat();
        let resource = [in_resource, field(2, &scope)].concat();
        let export = UnreadExport::from([unknown, field(1, &resource)].concat());
        let events = events(&export).unwrap();
        assert_eq!(events.len(), 1);
        assert!(events[0].model == Given::Text(b"m"));
    }

    #[test]
    fn bytes_that_are_not_protobuf_are_no_export() {
        let name = field(5, &field(1, NAME.as_bytes()));
        for record in [
            b"\x32\x05a".to_vec(),
            b"\x09\x01".to_vec(),
            b"\x08\x01".to_vec(),
            b"\x28\x01".to_vec(),
            b"\x30\x01".to_vec(),
            b"\x07".to_vec(),
            b"\x0c".to_vec(),
            b"\x00".to_vec(),
            b"\x7b".to_vec(),
            b"\x80".to_vec(),
            [field(1, b""), field(2, b"")].concat(),
            b"\xfa\x01\xff\xff\xff\xff\xff\xff\xff\xff\xff\x01".to_vec(),
        ] {
            let sent = [&name[..], &record].concat();
            assert!(LogRecord::decode(&*sent).is_err(), "{record:02x?}");
            assert!(events(&of_record(&sent)).is_err(), "{record:02x?}");
        }
        assert!(events(&b"\x0a\x01".to_vec().into()).is_err());
        assert!(events(&Vec::new().into()).unwrap().is_empty());
        let status = Status::from(NotAnExport);
        assert_eq!(status.code(), tonic::Code::InvalidArgument);
    }

    #[test]
    fn neither_depth_nor_a_group_that_never_ends_costs_the_stack() {
        let mut backwards = vec![];
        while backwards.len() < 1_000_000 {
            for tag in [1, 5] {
                let mut head = vec![tag << 3 | 2];
                prost::encoding::encode_varint(backwards.len() as u64, &mut head);
                backwards.extend(head.iter().rev());
            }
        }
        let value: Vec<_> = backwards.into_iter().rev().collect();
        let deep = [field(1, b"user.email"), field(2, &value)].concat();
        let sent = [field(5, &field(1, NAME.as_bytes())), field(6, &deep)].concat();
        assert!(LogRecord::decode(&*sent).is_err(), "prost gives up");
        assert_eq!(events(&of_record(&sent)).unwrap().len(), 1);
        let groups = vec![0x7b; 1024 * 1024];
        assert!(events(&groups.into()).is_err());
    }

    #[test]
    fn an_export_prints_its_length_and_nothing_in_it() {
        let export = export(vec![record("private", vec![])]);
        let printed = format!("{export:?}");
        assert_eq!(printed, format!("UnreadExport({} bytes)", export.0.len()));
    }
}
