use std::collections::{BTreeMap, BTreeSet};

use prost_types::field_descriptor_proto::Type;
use prost_types::{
    DescriptorProto, EnumDescriptorProto, FieldDescriptorProto, FileDescriptorProto,
    FileDescriptorSet,
};

const HOST_PACKAGE: &str = "brig.host.v1";
const WORKER_PACKAGE: &str = "brig.worker.v1";

fn breaches(set: &FileDescriptorSet) -> Vec<String> {
    let mut found = Vec::new();
    let mut messages = BTreeMap::new();
    for file in &set.file {
        if ![HOST_PACKAGE, WORKER_PACKAGE].contains(&file.package()) {
            found.push(format!(
                "{}: is in neither {HOST_PACKAGE} nor {WORKER_PACKAGE}",
                file.name()
            ));
            continue;
        }
        if file.syntax() != "proto3" {
            found.push(format!("{}: is not proto3", file.name()));
        }
        let scope = format!(".{}", file.package());
        check_enums(&scope, &file.enum_type, &mut found);
        for message in &file.message_type {
            collect_messages(&scope, message, &mut messages);
        }
    }
    for (name, message) in &messages {
        check_message(name, message, &mut found);
    }
    let every_request = requests(&set.file, &messages, &[HOST_PACKAGE, WORKER_PACKAGE]);
    for (name, field) in fields_of(&every_request, &messages) {
        if is_map(field, &messages) {
            found.push(format!("{name}: is a map in a request"));
        }
    }
    let worker_requests = requests(&set.file, &messages, &[WORKER_PACKAGE]);
    for (name, field) in fields_of(&worker_requests, &messages) {
        if field.r#type() == Type::Bytes {
            found.push(format!("{name}: is bytes in a Worker's request"));
        }
    }
    found
}

fn collect_messages<'a>(
    scope: &str,
    message: &'a DescriptorProto,
    messages: &mut BTreeMap<String, &'a DescriptorProto>,
) {
    let name = format!("{scope}.{}", message.name());
    for nested in &message.nested_type {
        collect_messages(&name, nested, messages);
    }
    messages.insert(name, message);
}

fn check_enums(scope: &str, enums: &[EnumDescriptorProto], found: &mut Vec<String>) {
    for item in enums {
        let has_unspecified = item
            .value
            .iter()
            .any(|value| value.number() == 0 && value.name().ends_with("_UNSPECIFIED"));
        if !has_unspecified {
            found.push(format!(
                "{scope}.{}: has no zero value named …_UNSPECIFIED",
                item.name()
            ));
        }
    }
}

fn check_message(name: &str, message: &DescriptorProto, found: &mut Vec<String>) {
    check_enums(name, &message.enum_type, found);
    for field in &message.field {
        if matches!(field.r#type(), Type::Float | Type::Double) {
            found.push(format!("{name}.{}: is floating-point", field.name()));
        }
        if field.type_name().starts_with(".google.protobuf.") {
            found.push(format!("{name}.{}: is a well-known type", field.name()));
        }
    }
    for (index, oneof) in (0..).zip(&message.oneof_decl) {
        let numbers: BTreeSet<i32> = message
            .field
            .iter()
            .filter(|field| field.oneof_index == Some(index))
            .map(FieldDescriptorProto::number)
            .collect();
        let consecutive = numbers
            .iter()
            .zip(numbers.iter().skip(1))
            .all(|(lower, higher)| lower + 1 == *higher);
        if !consecutive {
            found.push(format!(
                "{name}.{}: is a oneof whose field numbers are not consecutive",
                oneof.name()
            ));
        }
    }
}

fn requests(
    files: &[FileDescriptorProto],
    messages: &BTreeMap<String, &DescriptorProto>,
    packages: &[&str],
) -> BTreeSet<String> {
    let mut waiting: Vec<String> = files
        .iter()
        .filter(|file| packages.contains(&file.package()))
        .flat_map(|file| &file.service)
        .flat_map(|service| &service.method)
        .map(|method| method.input_type().to_owned())
        .collect();
    let mut reached = BTreeSet::new();
    while let Some(name) = waiting.pop() {
        if let Some(message) = messages.get(&name)
            && reached.insert(name)
        {
            waiting.extend(
                message
                    .field
                    .iter()
                    .filter(|field| field.r#type() == Type::Message)
                    .map(|field| field.type_name().to_owned()),
            );
        }
    }
    reached
}

fn fields_of<'a>(
    names: &BTreeSet<String>,
    messages: &BTreeMap<String, &'a DescriptorProto>,
) -> Vec<(String, &'a FieldDescriptorProto)> {
    names
        .iter()
        .filter_map(|name| Some((name, messages.get(name)?)))
        .flat_map(|(name, message)| {
            message
                .field
                .iter()
                .map(move |field| (format!("{name}.{}", field.name()), field))
        })
        .collect()
}

fn is_map(field: &FieldDescriptorProto, messages: &BTreeMap<String, &DescriptorProto>) -> bool {
    messages
        .get(field.type_name())
        .and_then(|message| message.options.as_ref())
        .is_some_and(prost_types::MessageOptions::map_entry)
}

mod tests {
    use prost::Message;
    use protox::Compiler;
    use protox::file::{ChainFileResolver, File, FileResolver, GoogleFileResolver};

    use prost_types::MethodDescriptorProto;

    use super::*;

    struct Source(String);

    impl FileResolver for Source {
        fn open_file(&self, name: &str) -> Result<File, protox::Error> {
            if name == "test.proto" {
                File::from_source(name, &self.0)
            } else {
                Err(protox::Error::file_not_found(name))
            }
        }
    }

    fn breaches_of(source: String) -> Vec<String> {
        let mut resolver = ChainFileResolver::new();
        resolver.add(Source(source));
        resolver.add(GoogleFileResolver::new());
        let set = Compiler::with_file_resolver(resolver)
            .include_imports(true)
            .open_file("test.proto")
            .unwrap()
            .file_descriptor_set();
        breaches(&set)
    }

    fn worker_schema(items: &str) -> String {
        schema("brig.worker.v1", items)
    }

    fn schema(package: &str, items: &str) -> String {
        format!(
            "syntax = \"proto3\"; package {package}; \
             service S {{ rpc Call(Ask) returns (Answer); }} {items}"
        )
    }

    #[test]
    fn the_schema_breaches_no_rule() {
        let bytes = include_bytes!(concat!(env!("OUT_DIR"), "/descriptors.bin"));
        let set = FileDescriptorSet::decode(&bytes[..]).unwrap();
        let methods: Vec<String> = set
            .file
            .iter()
            .flat_map(|file| &file.service)
            .flat_map(|service| &service.method)
            .map(|method| method.input_type().to_owned())
            .collect();
        assert!(methods.contains(&".brig.host.v1.GetStatusRequest".to_owned()));
        assert!(methods.contains(&".brig.worker.v1.HelloRequest".to_owned()));
        assert_eq!(breaches(&set), Vec::<String>::new());
    }

    #[test]
    fn no_call_of_either_half_approves_and_no_request_speaks_of_it() {
        let bytes = include_bytes!(concat!(env!("OUT_DIR"), "/descriptors.bin"));
        let set = FileDescriptorSet::decode(&bytes[..]).unwrap();
        let services = set.file.iter().flat_map(|file| &file.service);
        let methods = services.flat_map(|it| &it.method);
        let names: Vec<_> = methods.map(MethodDescriptorProto::name).collect();
        assert!(names.contains(&"SendBack") && names.contains(&"Verdict"));
        let approves = |name: &&str| name.to_ascii_lowercase().contains("approv");
        assert_eq!(names.into_iter().find(approves), None);
        let mut messages = BTreeMap::new();
        for file in &set.file {
            let scope = format!(".{}", file.package());
            for message in &file.message_type {
                collect_messages(&scope, message, &mut messages);
            }
        }
        assert!(messages.keys().any(|name| approves(&&**name)));
        for request in requests(&set.file, &messages, &[HOST_PACKAGE, WORKER_PACKAGE]) {
            assert!(!approves(&&*request), "{request}");
            let fields = messages[&request].field.iter();
            let mut names = fields.map(FieldDescriptorProto::name);
            assert_eq!(names.find(approves), None, "{request}");
        }
    }

    #[test]
    fn no_call_of_either_half_marks_refusals_seen() {
        let bytes = include_bytes!(concat!(env!("OUT_DIR"), "/descriptors.bin"));
        let set = FileDescriptorSet::decode(&bytes[..]).unwrap();
        let services = set.file.iter().flat_map(|file| &file.service);
        let methods = services.flat_map(|it| &it.method);
        let names = methods.map(MethodDescriptorProto::name);
        let about: Vec<_> = names
            .filter(|name| name.contains("Refusal") || name.contains("Seen"))
            .collect();
        assert_eq!(about, ["ListRefusals"]);
        let mut messages = BTreeMap::new();
        for file in &set.file {
            let scope = format!(".{}", file.package());
            for message in &file.message_type {
                collect_messages(&scope, message, &mut messages);
            }
        }
        let asks = &messages[".brig.host.v1.ListRefusalsRequest"];
        assert!(asks.field.is_empty(), "{asks:?}");
        for request in requests(&set.file, &messages, &[HOST_PACKAGE, WORKER_PACKAGE]) {
            let fields = messages[&request].field.iter();
            let mut names = fields.map(FieldDescriptorProto::name);
            assert_eq!(names.find(|name| name.contains("seen")), None, "{request}");
        }
    }

    #[test]
    fn accepts_every_shape_the_rules_allow() {
        let source = worker_schema(
            "enum Kind { KIND_UNSPECIFIED = 0; KIND_REPORT = 1; } \
             message Ask { \
               optional string title = 1; \
               oneof which { string a = 2; string b = 3; } \
               Kind kind = 4; \
               repeated Ask children = 5; \
             } \
             message Answer { map<string, string> labels = 1; bytes body = 2; }",
        );
        assert_eq!(breaches_of(source), Vec::<String>::new());
    }

    #[test]
    fn refuses_a_map_in_a_request_of_either_half() {
        for package in [HOST_PACKAGE, WORKER_PACKAGE] {
            let source = schema(
                package,
                "message Ask { map<string, string> labels = 1; } message Answer {}",
            );
            assert_eq!(
                breaches_of(source),
                [format!(".{package}.Ask.labels: is a map in a request")]
            );
        }
    }

    #[test]
    fn refuses_a_map_and_bytes_deeper_in_a_request() {
        let source = worker_schema(
            "message Ask { repeated Part parts = 1; } \
             message Part { map<string, string> labels = 1; bytes body = 2; } \
             message Answer {}",
        );
        assert_eq!(
            breaches_of(source),
            [
                ".brig.worker.v1.Part.labels: is a map in a request",
                ".brig.worker.v1.Part.body: is bytes in a Worker's request",
            ]
        );
    }

    #[test]
    fn refuses_bytes_as_a_map_value_in_a_workers_request() {
        let source = worker_schema(
            "message Ask { map<string, bytes> bodies = 1; } \
             message Answer {}",
        );
        assert_eq!(
            breaches_of(source),
            [
                ".brig.worker.v1.Ask.bodies: is a map in a request",
                ".brig.worker.v1.Ask.BodiesEntry.value: is bytes in a Worker's request",
            ]
        );
    }

    #[test]
    fn allows_bytes_in_a_request_of_the_host_half() {
        let source = schema(
            HOST_PACKAGE,
            "message Ask { bytes body = 1; } message Answer {}",
        );
        assert_eq!(breaches_of(source), Vec::<String>::new());
    }

    #[test]
    fn refuses_a_oneof_whose_numbers_are_not_consecutive() {
        let source = worker_schema(
            "message Ask { oneof which { string a = 1; string b = 3; } string c = 2; } \
             message Answer { oneof which { string a = 1; string b = 3; } }",
        );
        assert_eq!(
            breaches_of(source),
            [
                ".brig.worker.v1.Answer.which: is a oneof whose field numbers are not consecutive",
                ".brig.worker.v1.Ask.which: is a oneof whose field numbers are not consecutive",
            ]
        );
    }

    #[test]
    fn refuses_an_enum_without_an_unspecified_zero_value() {
        let source = worker_schema(
            "enum Kind { KIND_REPORT = 0; KIND_UNSPECIFIED = 1; } \
             message Ask { enum Nested { NESTED_NONE = 0; } } \
             message Answer {}",
        );
        assert_eq!(
            breaches_of(source),
            [
                ".brig.worker.v1.Kind: has no zero value named …_UNSPECIFIED",
                ".brig.worker.v1.Ask.Nested: has no zero value named …_UNSPECIFIED",
            ]
        );
    }

    #[test]
    fn refuses_floating_point() {
        let source = worker_schema(
            "message Ask { float a = 1; } \
             message Answer { repeated double b = 1; message Unused { float c = 1; } }",
        );
        assert_eq!(
            breaches_of(source),
            [
                ".brig.worker.v1.Answer.b: is floating-point",
                ".brig.worker.v1.Answer.Unused.c: is floating-point",
                ".brig.worker.v1.Ask.a: is floating-point",
            ]
        );
    }

    #[test]
    fn refuses_any_and_the_well_known_types() {
        for (name, file) in [
            ("Any", "any"),
            ("Timestamp", "timestamp"),
            ("Duration", "duration"),
            ("StringValue", "wrappers"),
        ] {
            let source = worker_schema(&format!(
                "import \"google/protobuf/{file}.proto\"; \
                 message Ask {{}} \
                 message Answer {{ google.protobuf.{name} value = 1; }}"
            ));
            assert_eq!(
                breaches_of(source),
                [
                    format!(
                        "google/protobuf/{file}.proto: is in neither brig.host.v1 nor brig.worker.v1"
                    ),
                    ".brig.worker.v1.Answer.value: is a well-known type".to_owned(),
                ]
            );
        }
    }

    #[test]
    fn refuses_a_well_known_type_as_a_request() {
        let source = "syntax = \"proto3\"; package brig.worker.v1; \
                      import \"google/protobuf/empty.proto\"; \
                      service S { rpc Call(google.protobuf.Empty) returns (Answer); } \
                      message Answer {}";
        assert_eq!(
            breaches_of(source.to_owned()),
            ["google/protobuf/empty.proto: is in neither brig.host.v1 nor brig.worker.v1"]
        );
    }

    #[test]
    fn refuses_another_package_and_another_syntax() {
        assert_eq!(
            breaches_of("syntax = \"proto3\"; package brig.worker.v2;".to_owned()),
            ["test.proto: is in neither brig.host.v1 nor brig.worker.v1"]
        );
        assert_eq!(
            breaches_of("syntax = \"proto2\"; package brig.worker.v1;".to_owned()),
            ["test.proto: is not proto3"]
        );
    }
}
