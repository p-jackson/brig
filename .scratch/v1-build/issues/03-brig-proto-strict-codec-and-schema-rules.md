# 03: `brig-proto`: two packages, the strict codec and the schema-rule test

**What to build:** The Coordinator's interface exists as `.proto` files with generated types, one call on each half, so the Coordinator and both CLIs can be built against it. A request with an unknown field or a non-canonical encoding is refused by one codec for every method, and a test stops anyone from adding a schema shape the spec forbids.

**Spec:** [The protocol crates](../../v1-spec/spec.md#the-protocol-crates), [7.3 Our own code in front of the services](../../v1-spec/spec.md#73-our-own-code-in-front-of-the-services), [7.6 Schema rules](../../v1-spec/spec.md#76-schema-rules) and [ADR 0010](../../../docs/adr/0010-coordinator-interface-is-grpc-on-tonic.md).

**Blocked by:** [01](01-workspace-that-passes-xtask-ci.md).

**Status:** ready-for-agent

- [ ] The `.proto` files are compiled from `build.rs` by `protox`. Neither `protoc` nor `buf` is needed.
- [ ] tonic 0.14 with prost 0.14, with no TLS, no compression and without tonic's optional axum router.
- [ ] Two proto3 packages: `brig.worker.v1` with `Hello`, and `brig.host.v1` with `GetStatus`. Services, methods, messages and fields carry documentation.
- [ ] The strict codec re-encodes every decoded request and refuses it when the bytes differ. Tests show an unknown field refused and a non-canonical encoding refused, on both packages.
- [ ] The protocol version is one whole number that lives in `brig-proto` and travels as a request header.
- [ ] A unit test walks the generated descriptors and fails on any breach: a `map` field in a request; a `oneof` whose field numbers are not consecutive; an enum without a zero value named `…_UNSPECIFIED`; a floating-point field, `Any` or a well-known type; `bytes` in a Worker's request.
- [ ] The rule checker is itself tested against descriptors that breach each rule, so it is known to fail.
- [ ] `brig-worker` still depends on `brig-proto` only, and the dependency check passes.
- [ ] The OpenTelemetry message types are not added here. They arrive with Usage.
