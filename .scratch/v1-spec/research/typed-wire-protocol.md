# Typed wire protocol: Rust crates for the Coordinator's two callers

Research for the ticket [Typed wire protocol](../issues/17-typed-wire-protocol.md). Sources fetched 2026-12-27.

Every claim is tagged:

- **[verified]**: read in a primary source (the crates.io API, a project's repository at the released tag, its own docs, the RustSec advisory database, Docker's docs) or observed by a read-only command on this machine.
- **[inferred]**: follows from verified facts but was not itself read or run.
- **[not found]**: looked for and absent.

Nothing was run inside a Sandbox and no sbx state was changed. Section 9 lists what only a Sandbox trial can settle.

Source snapshots used throughout (shallow clones, read only):

| Project | Ref read | Date of ref |
|---|---|---|
| `grpc/grpc-rust` (tonic) | tag `tonic-v0.14.11` | 2026-12-15 |
| `tokio-rs/prost` | tag `v0.14.6` | 2026-11-12 |
| `connectrpc/connect-rust` | tag `v0.10.0` | 2026-12-10 |
| `anthropics/buffa` | tag `v0.10.0` | 2026-12-25 |
| `google/tarpc` | tag for 0.38.0 | 2026-08-11 |
| `paritytech/jsonrpsee` | tag `v0.26.2` | 2026-11-18 |
| `tokio-rs/axum` | `main` at `de3d9b5` | 2026-12-26 |
| `rustsec/advisory-db` | `main` at `3efcfee` | 2026-12-27 |
| `nicoburns/blessed-rs` (the data behind blessed.rs) | `main` at `6e317b7` | 2026-10-27 |
| `elazarl/goproxy` | `master` at `fd0c145` | 2026-11-30 |

## Short answer

- The only transport the sbx trial verified is plain HTTP/1.1. gRPC proper needs HTTP/2 from end to end, and nothing documented or tested says cleartext HTTP/2 crosses sbx's forward proxy. That single fact sorts the candidates more than crate quality does.
- **tonic with prost** is the most mature and the only RPC stack on blessed.rs, but it is HTTP/2 only unless gRPC-Web is added, and prost cannot refuse unknown fields.
- **connectrpc with buffa** (the Connect protocol) is the only candidate that gives a `.proto` schema with generated clients and servers and also runs as an ordinary HTTP/1.1 POST. It has the most explicit hardening controls. It is nine months old, pre-1.0, and has one listed maintainer.
- **Plain HTTP with shared serde types** has the smallest footprint and the strictest decoder (unknown and missing fields are both refused), and every crate in it is on blessed.rs. It has no schema language.
- **tarpc** is not HTTP and cannot use the forward proxy. **jsonrpsee** is JSON with more machinery and more dependencies than plain HTTP. **Protobuf over hand-written HTTP routes** is the Connect protocol without the generated code.
- Recommendation (section 8): write the contract in `.proto`, carry it with the Connect protocol through connectrpc, unary calls only, HTTP/1.1 only on Worker ports, and serve the hours-long wait as a long poll. Prove it with a short prototype before it becomes an ADR. The fallback with mature crates is tonic with tonic-web.

## 1. What the transport allows

These facts bind every candidate.

**What the trial saw.** Through sbx's HTTP proxy a request to `http://host.docker.internal:<port>` reaches the host service with `Host: localhost:<port>`. With the proxy bypassed it still arrives, with `Host: host.docker.internal:<port>`. Only plain HTTP/1.1 was tested. A proxy-injected secret is swapped in only on requests that go through the HTTP proxy. **[verified]** [sbx trial](../issues/15-sbx-trial.md), "Reaching the host" and "Delivering a secret".

**What Docker documents.** **[verified]**

- "Agents use a forward proxy for HTTP and HTTPS; other TCP traffic is forwarded transparently." `https://docs.docker.com/sandboxes/architecture/` (Networking).
- "The sandbox routes traffic through either a forward proxy or a transparent proxy depending on the client's configuration." and "Only the forward proxy injects credentials for AI services." `https://docs.docker.com/sandboxes/security/isolation/`.
- For rules with a method or path: "the sandbox HTTP proxy evaluates each request separately instead of deciding once per connection", "Those requests have to go through the proxy", and "A connection it can't inspect, such as one it handles transparently, is blocked rather than evaluated." `https://docs.docker.com/ai-governance/reference/network-rules/`.

**What Docker does not document.** None of those three pages mentions HTTP/2, h2c, gRPC or `CONNECT`. **[not found]**

**What the sbx binary contains.** sbx v0.57.0 on this machine embeds the Go proxy library `github.com/elazarl/goproxy`, including the symbols `serveH2Mitm`, `handleH2MitmStream` and `shouldFlushStreaming`, and also `golang.org/x/net/http2/h2c`. **[verified]** `strings` on `~/.docker/sbx/bin/sbx`. In upstream goproxy:

- HTTP/2 support is a switch: "AllowHTTP2, when true, enables HTTP/2 support in the proxy. Disabled by default." (`proxy.go`).
- The only place goproxy itself looks for cleartext HTTP/2 is inside a `CONNECT` tunnel it is intercepting, by peeking for the HTTP/2 client preface (`https.go`). It never calls the `h2c` package; it is a plain Go HTTP handler, so whether it can be spoken to in HTTP/2 without a tunnel depends on how the embedding program serves it.
- Its default upstream transport is Go's ordinary `http.Transport` (`proxy.go`), which speaks HTTP/1.1 to a cleartext upstream unless the embedding program replaces it. The second half of that sentence is **[inferred]** from Go's standard library behaviour.
- A response is flushed chunk by chunk when it is `text/event-stream` or has no `Content-Length`; the comment names "gRPC, Connect, chunked" (`http2.go`, `shouldFlushStreaming`).

**[verified]** in upstream goproxy at `fd0c145`, except where marked. Which goproxy version sbx vendors, whether sbx turns `AllowHTTP2` on, which of sbx's servers uses the `h2c` helper found in the binary, what sbx uses to reach the host port, and whether it accepts `CONNECT` to `localhost:<port>` are all unknown. **[not found]** The pieces for HTTP/2 are in the binary; nothing shows they are wired to the path a Worker would use.

**What follows.** **[inferred]**

1. HTTP/1.1 requests work on both paths. This is the only shape with evidence behind it.
2. gRPC on the forward-proxy path is unproven and has several ways to fail. A gRPC client speaks HTTP/2 with prior knowledge straight to its target. To cross a forward proxy it would have to open a `CONNECT` tunnel first, neither Rust gRPC client does that itself (section 3), and sbx would have to allow the tunnel and speak HTTP/2, with trailers, on both sides of it.
3. gRPC on the transparent path is plausible. The bypassed request arrived with its `Host` header untouched, which suggests that path does not rewrite HTTP. Whether it inspects the bytes at all is unknown.
4. If the Worker's port rule ever carries a method or path restriction, the documented behaviour blocks the transparent path, so only what the forward proxy can carry remains.
5. A proxy-injected token only works on the forward path. Choosing gRPC proper would therefore probably rule out the injected-token option that [Trust boundary and Worker auth](../issues/08-trust-boundary-and-worker-auth.md) still has open.
6. The client library decides the path. A Rust HTTP client uses the forward proxy only if it implements proxying. reqwest does by default: "System proxies are enabled by default", reading `HTTP_PROXY` and friends (**[verified]** `https://docs.rs/reqwest/latest/reqwest/`, version 0.13.5). tonic's `Channel` and connectrpc's built-in clients contain no proxy code (**[verified]** by search of both sources), so out of the box they would connect directly and land on the transparent path. That the Sandbox sets proxy environment variables is **[inferred]** from the trial's use of `curl --noproxy '*'` to bypass.

**The listener layout removes one constraint.** Each Worker has its own port and the host CLI has a unix socket, so the API never has to share a *listener* with the board, only a process. Topcoat is built on hyper and tokio, not axum, and serves from any `TcpListener` or `UnixListener` (**[verified]** [topcoat findings](topcoat.md), section 4). Every HTTP candidate below is a tower service on hyper 1.x, so each can run on its own listeners in the same tokio runtime, or be mounted inside Topcoat with `TowerRoute`. **[inferred]**; a scratch `Cargo.toml` holding topcoat 0.12.1, sqlx 0.8.6 and each candidate resolved to one hyper (1.13.1), one h2 (0.4.21) and one axum (0.8.9). **[verified]** by `cargo generate-lockfile`, nothing compiled.

## 2. Candidates at a glance

Versions, dates, owners and download counts are from the crates.io API on 2026-12-27. **[verified]**

| | tonic + prost | connectrpc + buffa | tarpc | jsonrpsee | axum + prost (hand-rolled) | axum + serde |
|---|---|---|---|---|---|---|
| Version, date | tonic 0.14.11, 2026-12-16; prost 0.14.6, 2026-11-12 | connectrpc 0.10.0, 2026-12-10; buffa 0.10.0, 2026-12-25 | 0.38.0, 2026-08-12 | 0.26.2, 2026-11-18 | axum 0.8.9, 2026-04-14; axum-extra 0.12.7, 2026-12-22 | axum 0.8.9; serde_json 1.0.157, 2026-12-07 |
| First release | 2018 (tonic), 2017 (prost) | 2026-03 (two yanked placeholders in 2025-10) | 2016 | 2020 | 2021 | 2014 to 2021 |
| Releases in 2026 | 9 and 4 | 19 and 16 | 1 | 3 | 1 (axum) | 1 (axum) |
| Total downloads | 541 M and 824 M | 11 M and 14 M | 11 M | 30 M | 711 M (axum) | 1.9 B (serde_json) |
| On blessed.rs | yes, both | no | no | no | axum and prost yes | yes, all |
| RustSec advisories | tonic 1 (2024), prost 1 (2020) | connectrpc 1 (2026), buffa 0 | 0 | 0 | prost 1 (2020) | serde_json 3 (all 2026-12, fixed) |
| `unsafe` in the crate itself | tonic 13 lines, prost 12 | connectrpc 0 (`deny(unsafe_code)`), buffa 241 | 0 | 2 | 0 in axum | 0 in axum |
| Fuzzed upstream | prost: OSS-Fuzz. tonic: none found | buffa: own targets, not in CI. connectrpc: none found | none found | none found | prost: OSS-Fuzz | serde_json: OSS-Fuzz |
| Extra crates over the baseline | 16 | 13 minimal, 21 with defaults | 21 | 26 | 14 with reqwest | 9 with reqwest |
| Schema | `.proto` | `.proto` | Rust trait | Rust trait | `.proto` or Rust structs | Rust structs |
| Needs HTTP/2 | yes (no with tonic-web) | no | not HTTP | no | no | no |
| Passes an HTTP/1.1 forward proxy | only as gRPC-Web | yes | no | yes | yes | yes |
| Unix socket | yes | yes | yes | not built in | yes | yes |
| Refuses unknown fields | cannot | can, by a check | serde attribute | serde attribute | cannot with prost | serde attribute |
| Refuses a missing field | no (proto3) | no (proto3) | yes | yes | no with prost | yes |

How the measured rows were produced:

- **`unsafe`**: lines containing the keyword in the crate's own `src`, comments and lint attributes excluded. It says nothing about dependencies; hyper, h2, tokio and bytes all contain `unsafe` and sit under every HTTP candidate. **[verified]** by search of the cloned sources.
- **Extra crates**: `cargo tree` on scratch projects, counting crates a candidate adds to a baseline of topcoat 0.12.1, tokio, sqlx (SQLite), serde, serde_json and tracing (223 crates). Feature sets: tonic defaults with tonic-prost; connectrpc `server` + `client` without defaults, and again with defaults plus `axum`; tarpc with the JSON serde transport, TCP and unix; jsonrpsee `server` + `http-client` + `macros`; reqwest without default features. **[verified]**
- **blessed.rs**: the site's data file lists tonic ("gRPC, General Purpose"), prost (with the note "Use in conjunction with `protox` to avoid dependency on `protoc`"), axum, hyper, reqwest, serde, serde_json and tokio. It does not list tarpc, jsonrpsee, connectrpc, buffa, tower or h2. **[verified]** `data/crates.json`.
- **Fuzzed upstream**: a `fuzz` directory in the repository, or a project file in `google/oss-fuzz`. OSS-Fuzz has projects named `prost`, `serde_json`, `httparse` and `tokio`. It has none under the names `tonic`, `hyper`, `h2`, `axum`, `tarpc`, `jsonrpsee`, `buffa` or `connect-rust`. The h2 repository has its own `fuzz` directory; hyper's does not. **[verified]** for the names tried; other project names are **[not found]**.

## 3. Candidate by candidate

### 3.1 tonic with prost

**Quality.** **[verified]** unless marked.

- Owners: Carl Lerche, Lucio Franco and the `hyperium:tonic` team. Releases are published by GitHub trusted publishing.
- The repository has moved from `hyperium/tonic` to `grpc/grpc-rust`, the gRPC project's own Rust effort. Its README warns: "tonic's master branch is currently preparing breaking changes. For the most recently *released* code, look to the 0.14.x branch." The same repository now holds a separate `grpc` crate (0.9.0, 2026-05-28) whose README says "This version is a preview and not recommended for any production use." So the 0.14 line is stable and maintained, and a breaking successor is coming.
- prost is in maintenance mode by its own account: "The current maintainer is not contributing new features and doesn't have the time to review new features. Bug fixes and small improvements are welcome", and "security fixes will be released as soon as possible."
- Advisories: RUSTSEC-2024-0376 (a remote client could make the accept loop exit; fixed in 0.12.3) and RUSTSEC-2020-0002 (stack overflow on a crafted message; fixed in prost 0.6.1). The HTTP/2 layer underneath, h2, has four denial-of-service advisories (2023-0034, 2024-0003, 2024-0332, 2026-0258), all fixed.
- MSRV 1.88. This machine has rustc 1.100.1.

**Transport fit.**

- gRPC is HTTP/2 only: the spec describes "gRPC carried over HTTP2 framing" and requires that "Status must be sent in Trailers even if the status code is OK." **[verified]** `https://github.com/grpc/grpc/blob/master/doc/PROTOCOL-HTTP2.md`.
- tonic's client builds only an HTTP/2 connection, and for an `http://` endpoint that is cleartext HTTP/2 with prior knowledge. The server is HTTP/2 only unless `accept_http1(true)` is set, which its docs say "is only useful when developing `grpc-web` enabled services." **[verified]** `tonic/src/transport/channel/service/connection.rs`, `tonic/src/transport/server/mod.rs`.
- No proxy support in the client. A custom connector can be supplied through `Endpoint::connect_with_connector`. **[verified]**
- Unix sockets: supported on both sides (`examples/src/uds`, `transport/channel/uds_connector.rs`). **[verified]**
- Sharing a process: `Routes::into_axum_router()` turns the services into an axum router, which is a tower service. **[verified]** `tonic/src/service/router.rs`.
- The HTTP/1.1 escape route is **tonic-web** (0.14.11, same repository, 23 M downloads): the gRPC-Web protocol, with a server layer (`GrpcWebLayer`) and a client layer (`GrpcWebClientLayer`). gRPC-Web carries unary and server-streaming calls. **[verified]** `tonic-web/src/lib.rs`; the streaming limit is from the gRPC-Web spec and is **[inferred]** here.

**Hardening.** **[verified]** in `tonic/src/transport/server/mod.rs`, `tonic/src/codec/decode.rs`, `tonic/src/service/interceptor.rs`.

- Size: each message's 4-byte length prefix is checked against `max_decoding_message_size` before the body is buffered. Default 4 MiB, set per generated service. Decompression is bounded by the same limit.
- Unknown fields: prost's generated decoder skips them and keeps nothing (`_ => skip_field(...)`), and the repository has no option to retain or refuse them. Recursion is capped at 100.
- Timeouts and concurrency: `timeout`, `concurrency_limit_per_connection`, `load_shed`, `max_concurrent_streams`, `max_connection_age`, HTTP/2 keep-alive, `http2_max_header_list_size`. A client-sent `grpc-timeout` is honoured, and the shorter of client and server wins. The timeout does not bound a streaming response.
- Auth before decode: an interceptor sees `Request<()>`, headers only.

**Fuzzing entry points.** `prost::Message::decode(&[u8])` for each request type. `tonic::codec::Streaming::new_request` is public and takes a body, so the length-prefix framing can be driven with arbitrary bytes. The whole service is a tower service and can be called in-process with a built `http::Request`. **[verified]** that the functions exist; the targets are **[inferred]**.

**Build.** `tonic-prost-build` in `build.rs` runs `protoc` unless given a descriptor set; `compile_fds` accepts one, and `protox` (0.10.0, 2026-10-07, one maintainer, `deny(unsafe_code)`, 29 M downloads) compiles `.proto` files in pure Rust for exactly this use. **[verified]** tonic and protox READMEs. `protoc` and `buf` are not installed on this machine. **[verified]** `which`.

### 3.2 connectrpc with buffa (the Connect protocol)

**What it is.** The Connect protocol (connectrpc.com) is the gRPC family's HTTP-friendly member. "Over HTTP, bidirectional streaming requires HTTP/2, while the other RPC types also support HTTP/1.1." "Unary RPCs use the application/proto and application/json Content-Types." "The protocol doesn't use HTTP trailers at all, so it works with any networking infrastructure." A unary call is a `POST` to `/<package>.<Service>/<Method>`. **[verified]** `https://connectrpc.com/docs/protocol/`.

`connectrpc` is the Rust implementation in the Connect project's own GitHub organisation. One set of handlers answers Connect, gRPC and gRPC-Web. Its messages come from `buffa`, a new protobuf runtime, not prost. **[verified]** README.

**Quality.** **[verified]** unless marked.

- Age: the repository was created 2026-03-04 and the first usable release (0.2.0) was 2026-03-17. Minor versions went from 0.2 to 0.10 in nine months, and under Cargo's rules every 0.x minor may break. README: "pre-1.0. The API surface is settling but may shift in 0.x."
- People: `MAINTAINERS.md` lists one current maintainer (Iain McGinniss, Anthropic). crates.io owners are that maintainer, one other person and an account named `bufdev`. buffa has one crates.io owner and lives at `anthropics/buffa`. Both publish through GitHub trusted publishing.
- buffa's README describes it as "Written by Claude and friends".
- Conformance: the README claims the full ConnectRPC conformance suite passes, "3,600 server and 6,872 client tests across the three protocols", and buffa claims the protobuf binary and JSON conformance suite. Not re-run here.
- Advisories: RUSTSEC-2026-0304 (2026-09-21). Finished client-streaming and bidirectional calls kept reading a stalled request body with no time limit. Fixed in 0.8.2 and 0.9.1. "This advisory covers client-streaming and bidirectional-streaming calls only", so a unary-only service was not exposed. buffa has none. Few advisories on a nine-month-old crate mostly reflects how little it has been examined.
- Security process: reports go to the Connect project (acknowledged "within 5 working days"); buffa's go through Anthropic's HackerOne programme.
- `unsafe`: none in connectrpc. 241 lines across 19 files in buffa, which implements zero-copy views.
- Fuzzing: buffa ships six libFuzzer targets and a script to run them, but no CI workflow runs them. connectrpc has no fuzzing anywhere in the repository at 0.10.0. **[not found]**
- connectrpc 0.10.0 depends on buffa 0.9, so the two must be pinned as a pair. MSRV 1.88.

**Transport fit.** **[verified]** `docs/guide.md`, `connectrpc/src/client/mod.rs`, `connectrpc/src/client/http2.rs`.

- Server: "handles HTTP/1.1, HTTP/2 with prior knowledge". It is a `tower::Service`, with `into_axum_service()` for mounting, and a documented custom accept loop (`serve_connection`) for a unix socket or a per-connection policy. The accept loop can attach values to a connection's extensions "computed once per connection", which is where a port-per-Worker identity would go.
- Client: `HttpClient::plaintext()` uses HTTP/1.1 for `http://`; `Http2Connection::connect_plaintext` is cleartext HTTP/2 for gRPC; `connect_unix` and `lazy_unix` dial a unix socket.
- Proxy: none built in. Generated clients are generic over `ClientTransport`, which any tower service taking an `http::Request` satisfies, so a proxy-aware transport can be supplied. That is extra code to write. **[inferred]**
- Serving HTTP/1.1 only on a Worker port, which would keep h2 off the untrusted boundary altogether, should be possible by driving hyper's HTTP/1 connection builder with the service. **[inferred]**, not shown in the guide.

**Hardening.** The guide has a "Production hardening" chapter and a section on what an unauthenticated request can cost. **[verified]** `docs/guide.md`.

- Size: `Limits` bounds the body as read (`max_request_body_size`, 4 MB), each message after decompression (`max_message_size`, 4 MB) and the memory a decode may expand into (`element_memory_limit`, 32 MiB). They are "enforced while reading and inflating". `Router::with_route_limits` sets them per method, so an Attachment upload and a status call can have different caps.
- Unknown fields: buffa keeps them by default and exposes them on each message, and `DecodeOptions::with_unknown_field_limit` caps their count. A handler or interceptor can therefore refuse a request that carries any. For JSON bodies the generated code ignores unknown names unless generated with `deny_unknown_json_fields`. Recursion is capped at 100. **[verified]** `buffa/src/message.rs`, `buffa/src/json.rs`. The exact check to write is **[inferred]**.
- Timeouts: `DeadlinePolicy` clamps the client's timeout header (`with_min`, `with_max`), sets a default when the client sends none, and can cut streams. The guide calls `with_max` "the most important one for any service that accepts untrusted callers". Header read timeout defaults to 30 s.
- Concurrency: `with_max_concurrent_streams`, `with_max_connection_age`. The advisory notes that the built-in server "does not limit the number of connections"; a custom accept loop can.
- Auth before the body: `Interceptor::intercept_head`, or tower middleware, runs "before the server reads any of the body". The guide says to compare secrets in constant time.

**Fuzzing entry points.** `buffa::Message::decode_from_slice` and `DecodeOptions::decode_from_slice` for each request type. `ConnectRpcService` implements `tower::Service<http::Request<B>>`, so a target can hand it a request built from fuzz input, with no socket, and exercise content negotiation, enveloping, decompression, limits and decode together. **[verified]** that these exist; the targets are **[inferred]**.

**Build.** `connectrpc-build` in `build.rs` "shells out to `protoc` (or `buf`, or reads a precompiled" descriptor set through `Config::descriptor_set`). The other documented route is `buf generate` with generated code checked into the repository, which the README recommends for checked-in code. **[verified]** Feeding it a descriptor set made by protox, to avoid `protoc`, is **[inferred]** and untested.

### 3.3 tarpc

- Schema is a Rust trait under `#[tarpc::service]`: "defining the schema in code, rather than in a separate language such as .proto". Messages are serde types. **[verified]** README.
- One maintainer does the releases; one release in 2026. "This is not an official Google product." Not on blessed.rs. No advisories, no fuzzing found. It pulls in OpenTelemetry unconditionally (21 extra crates). **[verified]**
- Transport is length-delimited frames over TCP or a unix socket, not HTTP. **[verified]** `tarpc/src/serde_transport.rs`. It therefore cannot pass the HTTP forward proxy, cannot take a proxy-injected token, and has no header to carry a bearer token; auth would be a hand-written first message. **[inferred]**
- Limits: frame size defaults to tokio-util's 8 MiB and is configurable; `max_concurrent_requests_per_channel`, `max_channels_per_key`; request deadlines default to 10 seconds, which is the opposite of what a long wait needs. **[verified]** tarpc and tokio-util sources.
- Verdict: ruled out for Workers by transport. Using it only for the host CLI would mean two protocol stacks.

### 3.4 jsonrpsee

- JSON-RPC 2.0 over HTTP and WebSocket. The API is a Rust trait under `#[rpc(server, client)]`; payloads are serde types. Maintained by Parity for its own node software; three releases in 2026; not on blessed.rs; no advisories; no fuzzing found. **[verified]**
- It passes an HTTP/1.1 proxy, since each call is a `POST`. Subscriptions need WebSocket. No unix-socket server is built in; its tower service could be served from one by hand. **[verified]** for the first two, **[inferred]** for the last.
- Limits: `max_request_body_size` and `max_response_body_size` default to 10 MB; `max_connections`; batch request limits. **[verified]** `server/src/server.rs`.
- Fuzz entry: `RpcModule::raw_json_request` runs a JSON string through dispatch in-process. **[verified]**
- Cost: 26 extra crates, the most of any candidate, including rustls and ring through its HTTP client. **[verified]**
- Verdict: it is still JSON, so it does not meet "more strongly typed than JSON", and it adds more than plain HTTP with serde does.

### 3.5 Protobuf messages over hand-written HTTP/1.1 routes

- `axum-extra` has a `Protobuf<T>` extractor and response behind its `protobuf` feature, built on prost. It "does not expect a `Content-Type` header to be present". **[verified]** `axum-extra/src/protobuf.rs`.
- axum refuses bodies over 2 MB by default (`DefaultBodyLimit`), adjustable per route. **[verified]** `axum-core/src/extract/default_body_limit.rs`.
- Everything is mature and on blessed.rs, but routes, error format and the client are written by hand, so the schema covers messages and not the service. prost's unknown-field behaviour applies. 14 extra crates with reqwest as the client.
- Verdict: this is the Connect protocol's unary form without generated code or a specified error format. If protobuf over HTTP/1.1 is wanted, the choice is really between this and 3.2.

### 3.6 Plain HTTP with serde types in a shared workspace crate

- One crate holds the request and response structs; the Coordinator and both CLIs depend on it, so a change that breaks either side fails to compile. All three are Rust in one workspace, and Workers are Claude Code driving the Worker CLI, so no other language ever needs the schema. **[inferred]** from the map's constraints.
- Serving: axum (4 extra crates), or Topcoat's own `#[route]` handlers with `Json<T>` (none). reqwest as the client adds 5 more and honours the Sandbox's proxy settings. axum is not released often (one release in 2026) but is the tokio project's and is on blessed.rs. **[verified]**
- Strictness: `#[serde(deny_unknown_fields)]` makes serde "Always error during deserialization when encountering unknown fields" (it cannot be combined with `flatten`). A missing non-optional field and an unknown enum variant are errors by default. **[verified]** `https://serde.rs/container-attrs.html`; the last sentence is serde's standard derive behaviour, **[inferred]** here.
- Limits: axum's 2 MB default body limit, per-route overrides, tower's timeout and concurrency layers, hyper's 30 s header read timeout. `axum::serve` exposes no hyper tuning; the repository has a `serve-with-hyper` example for that. **[verified]**
- Advisories: three against serde_json, all dated 2026-12-06 and fixed in 1.0.157. Two concern `RawValue` and one concerns parsing into `Value`; none concerns decoding into plain typed structs. Worker-facing types should avoid `Value` and `RawValue`. **[verified]** advisory texts; the advice is **[inferred]**.
- Fuzz entry: `serde_json::from_slice::<T>` per request type, and the router as a tower service.
- Schema as a document: there is no `.proto`. Topcoat 0.12.1 has an `openapi` feature that can describe such routes (**[verified]** [topcoat findings](topcoat.md)).
- Verdict: lowest risk and strictest decoding. It is JSON, which the Operator said they want to move beyond.

### 3.7 Looked at and set aside

- **`grpc` 0.9.0**, the gRPC project's new crate: "a preview and not recommended for any production use", and connectrpc's README notes it "is a client channel with no server". **[verified]**
- **`protobuf` 4.x**, Google's own Rust protobuf: connectrpc's benchmark notes say building it compiles C++ and needs cmake. **[verified]** as that README's statement; not examined further.
- **`axum-connect`** (0.5.3, last release 2025-06, 26 k downloads) and **`connect-rpc`** (0.1.0, 2024): superseded by the official crate. **[verified]** crates.io.
- **Schema-level validation rules**: `protovalidate` on crates.io is an empty 0.0.0 placeholder; `prost-validate` implements the older protoc-gen-validate and was last released 2025-11. **[verified]** crates.io. Field-level caps would be hand-written in every candidate.

## 4. Unknown fields, missing fields and "malformed input is refused"

- **Protobuf accepts more than it looks like.** In proto3 an absent field is not an error: "accessing that field in the parsed object returns the default value for that field". There are no required fields. Unknown fields are tolerated by design: "Proto3 messages preserve unknown fields and include them during parsing and in the serialized output". **[verified]** `https://protobuf.dev/programming-guides/proto3/`. An empty body is therefore a valid message of any type, with every field at its default. **[inferred]**
- **prost** drops unknown fields silently and offers no way to refuse them. **buffa** keeps and counts them, so they can be refused. **serde** refuses them with one attribute and refuses missing fields without one. (Sections 3.1, 3.2, 3.6.)
- **So no protobuf decoder satisfies "malformed input is refused" by itself.** With either protobuf runtime the Coordinator needs a conversion from the generated message into its own domain type that checks presence, ranges, lengths and enum values, and that conversion is the place for the hard size caps on Worker text. With serde the same checks can live in the types' own `Deserialize` implementations. **[inferred]**
- That conversion is a natural second fuzz target in the protobuf designs: bytes to message to domain type must never panic and never yield an out-of-range value. **[inferred]**

## 5. Waiting for hours

A Worker that gives a "review first" Verdict keeps its claim and waits for the Operator's decision, possibly for hours.

- **Streaming.** gRPC streaming needs HTTP/2. Connect server-streaming works over HTTP/1.1 (section 3.2). goproxy flushes a response of unknown length chunk by chunk (section 1), so a stream might cross the forward proxy unbuffered, but how long sbx keeps an idle connection open on either path is unknown. **[inferred]** and **[not found]**. A stream would still need reconnect logic, since a Sandbox stops about 30 seconds after its last `sbx exec` when nothing else holds it up ([sbx trial](../issues/15-sbx-trial.md); behaviour with an interactive session attached was not tested).
- **Long poll.** A unary call such as "wait for a decision on this Task, newer than version N, for at most T seconds" returns the decision or "nothing yet", and the client calls again. It works over HTTP/1.1 on every HTTP candidate, each call is authenticated again, each handler has a bounded life that fits `DeadlinePolicy::with_max` or tonic's `timeout`, and a dropped connection costs one retry. It needs the hold time to be shorter than every timeout between the two ends, including sbx's, which is unknown. **[inferred]**
- **Plain polling.** Same call with T = 0 on an interval. Simplest; the cost is delay up to the interval. Load is negligible at a handful of Workers. **[inferred]**
- **Claude Code bounds the wait anyway.** In the Claude Code version this research ran under, a foreground shell command times out after 2 minutes by default and 10 minutes at most. **[verified]** from this session's tool definition; that the Worker's Claude Code behaves the same is **[inferred]**. A Worker CLI `wait` command therefore cannot block for hours in one call. It has to return "still waiting" within minutes and be run again, whatever the transport. That makes the CLI contract a bounded wait, which a long poll maps onto directly.
- On the Coordinator side, a decision would wake waiters through an in-process channel, the same kind Topcoat's live regions need for the board. **[inferred]** from the [topcoat findings](topcoat.md).

Streaming adds an untested dependency on sbx and buys nothing the CLI can use. A long poll with a hold of well under a minute, looped by the CLI for a few minutes per invocation, is the shape with the fewest unknowns.

## 6. Fuzzing entry points

| Candidate | Message decode | Framing and dispatch, in-process | Layers upstream already fuzzes |
|---|---|---|---|
| tonic + prost | `prost::Message::decode` | `codec::Streaming::new_request`; `Routes` as a tower service | prost (OSS-Fuzz); h2 (own targets) |
| connectrpc + buffa | `buffa::Message::decode_from_slice`, `DecodeOptions::decode_from_slice` | `ConnectRpcService` as a tower service | buffa (own targets, not in CI) |
| tarpc | serde decode of the generated request enum | length-delimited codec plus `tokio-serde` | none found |
| jsonrpsee | `serde_json::from_slice` | `RpcModule::raw_json_request` | serde_json (OSS-Fuzz) |
| axum + prost | `prost::Message::decode` | `Router` as a tower service | prost (OSS-Fuzz) |
| axum + serde | `serde_json::from_slice::<T>` | `Router` as a tower service | serde_json (OSS-Fuzz); httparse (OSS-Fuzz) |

In every design the Coordinator's own targets would be: each Worker request type's decode, the conversion to domain types where there is one, and the Worker-facing service called as a tower service with an arbitrary method, path, headers and body. prost and buffa both use `libfuzzer-sys` (cargo-fuzz), and buffa derives `arbitrary`. **[verified]** their `fuzz/Cargo.toml`. cargo-fuzz needs a nightly toolchain (**[verified]** as a comment in buffa's `fuzz/Cargo.toml`).

## 7. Build and schema sharing

In every candidate one workspace crate owns the contract and the Coordinator, the host CLI and the Worker CLI depend on it. **[inferred]**

| Candidate | What the shared crate holds | Code generation | `protoc` |
|---|---|---|---|
| tonic + prost | `.proto` files and the generated module | `tonic-prost-build` in `build.rs` | needed, unless protox supplies the descriptor set (documented by protox) |
| connectrpc + buffa | `.proto` files and the generated module | `connectrpc-build` in `build.rs`, or `buf generate` with the output checked in | `protoc` or `buf` needed at generation time; not needed by anyone building checked-in code |
| tarpc, jsonrpsee | a Rust trait and serde types | proc macro | no |
| axum + prost | `.proto` files, or structs with prost derives written by hand | `prost-build`, or none | only with `.proto` files |
| axum + serde | serde structs | none | no |

- Neither `protoc` nor `buf` is installed on this machine. **[verified]**
- Checked-in generated code means a schema change shows up as a reviewable diff and a plain `cargo build` needs no extra tool; the cost is a generation step with pinned plugin versions and a CI check that the output is current. **[inferred]**
- The Worker CLI reaches a Sandbox as a prebuilt binary in the kit ([sbx trial](../issues/15-sbx-trial.md)), so no code generation ever runs inside a Sandbox. **[inferred]**
- The two callers should get two services (one for Workers, one for the host side), each registered only on its own listeners, so a Worker port cannot route to a host-only call. Every candidate with a router supports this. **[inferred]**

## 8. Recommendation and trade-offs

**Recommended.**

1. Write the contract in `.proto` files, as two services, in one workspace crate.
2. Carry it with the **Connect protocol through connectrpc 0.10 and buffa 0.9**, pinned to exact versions.
3. Use **unary calls only** towards Workers, served over **HTTP/1.1 only** on each Worker's port, in the binary protobuf encoding. connectrpc can be built without its JSON codec, which leaves one decoder to cap and fuzz.
4. Serve the same handlers to the host CLI on the unix socket.
5. Serve the long wait as a **long poll** (section 5).
6. Authenticate in `intercept_head` or a tower layer, set per-method `Limits` and a `DeadlinePolicy` with a maximum, refuse requests that carry unknown fields, and convert every message into a checked domain type before it touches state.

**Why this one.**

- It is the only candidate that gives the Operator what they asked for (a schema language, generated typed clients and servers) and also travels as the one thing the trial proved crosses the Sandbox boundary: an HTTP/1.1 request. It works on both the forward-proxy and the transparent path, so it leaves the token-delivery choice open.
- It keeps HTTP/2, and h2's history of denial-of-service bugs, off the untrusted boundary.
- Its hardening controls are the most complete and the best documented of the candidates, and it is the only protobuf option that can refuse unknown fields.
- The same handlers also speak gRPC. If a Sandbox trial later shows cleartext HTTP/2 passes, nothing needs rewriting to use it.

**What it costs.**

- **Maturity.** connectrpc and buffa are nine months old, pre-1.0, with one listed maintainer and a breaking release roughly every month so far. They are not on blessed.rs. buffa is a new protobuf runtime with 241 lines of `unsafe` that no continuous fuzzing covers. connectrpc has already had one denial-of-service advisory. This sits on the boundary that faces untrusted Workers.
- **Mitigations.** Pin exact versions and upgrade deliberately. Fuzz our own request types through buffa and the whole service (section 6), which also gives buffa's decoder the coverage upstream does not run in CI. Run `cargo audit` or `cargo deny` in CI. Keep handlers thin over domain types so the runtime can be replaced.
- **Tooling.** `protoc` or `buf` is needed to generate code, plus a decision between `build.rs` and checked-in output.
- **A proxy-aware client is extra work** if the Worker CLI must use the forward proxy (for an injected token or HTTP rules), because connectrpc's client has no proxy support.

**Before it becomes an ADR**, a prototype should show: a two-service `.proto` generating cleanly; the service running HTTP/1.1 only on a TCP port and on a unix socket beside a Topcoat page in one process; a request with an unknown field, an oversized body and a missing token each refused; and one fuzz target running. The Sandbox checks in section 9 belong with it.

**If the Operator weighs maturity above transport fit: tonic with prost.** The crates are the ecosystem standard, blessed, and prost is fuzzed continuously. Used as gRPC proper it depends on cleartext HTTP/2 crossing sbx, which is untested, probably confines Workers to the transparent path and rules out the injected token. Used with tonic-web (gRPC-Web) it runs over HTTP/1.1 with the same mature crates, at the price of a browser-oriented protocol, a hand-assembled Rust client, HTTP/2 still enabled on the server unless served by hand, and no way to refuse unknown fields. The same `.proto` files serve either runtime, so starting with connectrpc does not lock the schema in; the handler code would need porting from buffa types to prost types.

**If the Operator weighs risk above having a schema language: axum (or Topcoat routes) with serde.** Fewest dependencies, all blessed, the strictest decoder, nothing to generate. The typing is real at compile time on both ends because both ends are this workspace. It is JSON on the wire, and the Operator has said they prefer to move past that.

**Not recommended:** tarpc (cannot use the proxy, no HTTP auth), jsonrpsee (JSON with more weight), hand-rolled protobuf routes (Connect without the generated code).

## 9. Needs a Sandbox trial

None of these could be tested from outside a Sandbox. The first two decide whether gRPC proper is available at all; the rest apply to the recommended design too.

1. **Cleartext HTTP/2 on the transparent path.** Does an HTTP/2 prior-knowledge connection (a gRPC call) from a Sandbox to `host.docker.internal:<port>`, with the proxy bypassed, reach a host listener intact?
2. **Cleartext HTTP/2 through the forward proxy.** Does the proxy accept `CONNECT localhost:<port>` or `CONNECT host.docker.internal:<port>` for a plain-HTTP port, and does HTTP/2 inside that tunnel reach the host as HTTP/2, with trailers? Does anything work without `CONNECT`?
3. **A real RPC-shaped HTTP/1.1 request.** A `POST` with `Content-Type: application/proto`, an `Authorization` header and a binary body of around 1 MiB, on both paths: does it arrive byte for byte, is there a body size limit, and is the response body returned intact?
4. **How long a held request survives.** An HTTP/1.1 request the host answers after 30 s, 60 s, 5 min and 10 min, on both paths. This sets the long-poll hold time.
5. **Streaming responses.** A chunked HTTP/1.1 response that sends a small message every few seconds: is each chunk delivered as sent or buffered by the proxy, and for how long does the stream live?
6. **Sandbox stop and start.** What a client inside sees on an in-flight request when the Sandbox stops and is started again, and whether a held request keeps a Sandbox up.
7. **Proxy environment.** Which proxy variables are set inside a Sandbox (`HTTP_PROXY`, `NO_PROXY`, others), and which path a Rust client takes by default: one with no proxy support (hyper, connectrpc, tonic) and one that reads the environment (reqwest).
8. **Injected token on a POST.** Whether the proxy-injected `Authorization` swap, already seen on a simple request, also happens on a `POST` with a body, and on HTTP/2 if item 2 works.
9. **A method and path rule on the Worker's port.** With `--method POST --path '/<package>.<Service>/**'` on the `localhost:<port>` rule: are proxied requests still allowed, is the bypass path blocked as documented, and does that hold for both `Host` forms?

## 10. Not checked

- Compile times and binary sizes. Dependency counts stand in for them.
- The conformance and benchmark claims in the connectrpc and buffa READMEs.
- How much of each project's `unsafe` is reachable from decoding a request.
- Whether protox output feeds `connectrpc-build` without change.
- Whether reqwest 0.13 can dial a unix socket for the host CLI; hyper-util can with a custom connector.
- Commit and contributor history beyond what the README, `MAINTAINERS.md` and crates.io show.
- Windows and macOS. The Operator's machine is Linux.

## Sources

- crates.io API: `https://crates.io/api/v1/crates/<name>`, `/owners`, `/<version>/dependencies` for tonic, tonic-build, tonic-prost, tonic-prost-build, tonic-web, prost, prost-build, protox, connectrpc, connectrpc-build, buffa, tarpc, jsonrpsee, axum, axum-extra, hyper, h2, hyper-util, tower, tower-http, serde, serde_json, grpc, protobuf, axum-connect, connect-rpc, prost-validate, protovalidate, postcard-rpc.
- Repositories at the refs in the table at the top: `https://github.com/grpc/grpc-rust`, `https://github.com/tokio-rs/prost`, `https://github.com/connectrpc/connect-rust`, `https://github.com/anthropics/buffa`, `https://github.com/google/tarpc`, `https://github.com/paritytech/jsonrpsee`, `https://github.com/tokio-rs/axum`, `https://github.com/andrewhickman/protox`, `https://github.com/elazarl/goproxy`.
- RustSec: `https://github.com/rustsec/advisory-db`, directories under `crates/` for each crate named in section 2.
- blessed.rs data: `https://github.com/nicoburns/blessed-rs/blob/main/data/crates.json`.
- OSS-Fuzz project files: `https://github.com/google/oss-fuzz/tree/master/projects/` (`prost`, `serde_json`, `httparse`, `tokio` present).
- Specs: `https://connectrpc.com/docs/protocol/`, `https://github.com/grpc/grpc/blob/master/doc/PROTOCOL-HTTP2.md`, `https://protobuf.dev/programming-guides/proto3/`.
- Docs: `https://serde.rs/container-attrs.html`, `https://docs.rs/reqwest/latest/reqwest/`, `https://connectrpc.com/docs/governance/security`.
- Docker: `https://docs.docker.com/sandboxes/architecture/`, `https://docs.docker.com/sandboxes/security/isolation/`, `https://docs.docker.com/ai-governance/reference/network-rules/`.
- This machine, read only: `sbx version` (v0.57.0), `strings` on the sbx binary, `sbx policy allow network --help`, `which protoc buf`, `rustc --version` (1.100.1), locally cached sources of hyper 1.13.1, tokio-util 0.7.20 and topcoat-router 0.12.1.
- Earlier findings in this effort: [sbx trial](../issues/15-sbx-trial.md), [sbx mechanics](sbx-mechanics.md), [topcoat](topcoat.md).
