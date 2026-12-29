# 03: `brig-proto`: two packages, the strict codec and the schema-rule test

**What to build:** The Coordinator's interface exists as `.proto` files with generated types, one call on each half, so the Coordinator and both CLIs can be built against it. A request with an unknown field or a non-canonical encoding is refused by one codec for every method, and a test stops anyone from adding a schema shape the spec forbids.

**Spec:** [The protocol crates](../../v1-spec/spec.md#the-protocol-crates), [7.3 Our own code in front of the services](../../v1-spec/spec.md#73-our-own-code-in-front-of-the-services), [7.6 Schema rules](../../v1-spec/spec.md#76-schema-rules) and [ADR 0010](../../../docs/adr/0010-coordinator-interface-is-grpc-on-tonic.md).

**Blocked by:** [01](01-workspace-that-passes-xtask-ci.md).

**Status:** resolved

- [x] The `.proto` files are compiled from `build.rs` by `protox`. Neither `protoc` nor `buf` is needed.
- [x] tonic 0.14 with prost 0.14, with no TLS, no compression and without tonic's optional axum router.
- [x] Two proto3 packages: `brig.worker.v1` with `Hello`, and `brig.host.v1` with `GetStatus`. Services, methods, messages and fields carry documentation.
- [x] The strict codec re-encodes every decoded request and refuses it when the bytes differ. Tests show an unknown field refused and a non-canonical encoding refused, on both packages.
- [x] The protocol version is one whole number that lives in `brig-proto` and travels as a request header.
- [x] A unit test walks the generated descriptors and fails on any breach: a `map` field in a request; a `oneof` whose field numbers are not consecutive; an enum without a zero value named `…_UNSPECIFIED`; a floating-point field, `Any` or a well-known type; `bytes` in a Worker's request.
- [x] The rule checker is itself tested against descriptors that breach each rule, so it is known to fail.
- [x] `brig-worker` still depends on `brig-proto` only, and the dependency check passes.
- [x] The OpenTelemetry message types are not added here. They arrive with Usage.

## Comments

### 2026-12-29: built

- **Requests are strict, responses are not.** One code generation run makes the messages and the servers with the strict codec. A second makes the clients on tonic's ordinary codec. The spec's rule is about requests, a response may hold a `map`, and a strict client would report the Coordinator's own answer as `InvalidArgument`.
- **`decode_strict`** is the check as a plain function on bytes, for the fuzz target in [08](08-fuzzing-in-ci-first-targets.md).
- **The non-canonical tests use the answers.** `HelloRequest` and `GetStatusRequest` have no fields, so every byte sent in one is an unknown field. The tests read non-canonical `HelloResponse` and `GetStatusResponse` bytes through `decode_strict` instead. The unknown field is tested through each generated server.
- **The header** is `brig-protocol-version`, and the version starts at 1. `send_protocol_version` is a client's interceptor and `has_supported_protocol_version` is the server's check. The Refusal's status and words are left to the Coordinator, because the two halves word it differently.
- **`GetStatus`** answers with the version, the commit and the protocol version. How long the Coordinator has been up arrives with [05](05-database-migrations-and-injected-clock.md), the rest with what it reports on.
- **The rule checker** also fails on a file outside the two packages and on one that is not proto3. "Never for Moves" and "a removed number is `reserved`" are not checked, because a descriptor does not show either.
- **tonic's features:** `brig-proto` turns on `codegen` only. The Coordinator adds `server` and a CLI adds `channel`. The generated clients have no `connect()`, so a CLI makes its own channel.
- **The licence allow list** gains Zlib, which is compatible with GPL version 3, for `foldhash`. Only the build uses it.
