# Typed wire protocol

Type: research
Status: resolved

## Question

Which Rust crates could carry a strongly typed, schema-defined protocol between the Coordinator and its two kinds of caller, and how good are they?

The Operator prefers gRPC or something equally typed over hand-written JSON, with the choice resting on crate quality. [Trust boundary and Worker auth](08-trust-boundary-and-worker-auth.md) fixed what the protocol must do; this ticket finds what is available.

The two callers:

- **Workers** (untrusted). Each Worker has its own Coordinator port on `127.0.0.1`, reached from inside its Sandbox as `host.docker.internal:<port>`, through sbx's HTTP proxy or bypassing it. Every request carries a bearer token.
- **The host CLI** (trusted), over a unix socket.

For each candidate (at least: tonic with prost, a Connect-protocol implementation, tarpc, a JSON-RPC crate, protobuf messages over plain HTTP/1.1, and plain HTTP with serde types shared through a workspace crate):

- **Quality.** Maintainers, version, release cadence, whether it is on https://blessed.rs, RustSec advisories, fuzzing history, amount of `unsafe`, dependency weight.
- **Transport fit.** Whether it needs HTTP/2, whether it runs over cleartext HTTP/2, whether it can pass an HTTP forward proxy such as sbx's, whether it supports unix sockets, and whether it can share a process with axum and topcoat.
- **Hardening.** Whether message size can be capped before decoding, what happens to unknown fields (protobuf keeps or ignores them by design, and the trust decision wants malformed input refused), and what timeouts and concurrency limits exist.
- **Fuzzing.** Where the decoding entry points are for a fuzz target.
- **Build.** Code generation, any need for `protoc`, and how the schema is shared between the two CLIs and the Coordinator.
- **Waiting.** How a Worker that waits hours for the Operator's decision would be served (streaming, long poll, or polling).

End with a recommendation and its trade-offs. Mark anything that could only be confirmed by a test inside a Sandbox, in particular whether cleartext HTTP/2 survives sbx's proxy.

## Answer

Findings: [../research/typed-wire-protocol.md](../research/typed-wire-protocol.md). Facts are as of 2026-12-27. Nothing was run inside a Sandbox.

The fact that sorts the candidates: the sbx trial only verified plain HTTP/1.1, and gRPC proper needs HTTP/2 from end to end. Docker's docs say nothing about HTTP/2 through the proxy. A proxy-injected token and any method or path rule only work on the forward-proxy path.

- **tonic with prost** (0.14.11 and 0.14.6): the most mature and the only RPC stack on blessed.rs, and prost is fuzzed in OSS-Fuzz. It is HTTP/2 only unless tonic-web (gRPC-Web) is added, its client has no proxy support, and prost silently drops unknown fields with no way to refuse them. prost is in maintenance mode and tonic's main branch is preparing breaking changes.
- **connectrpc with buffa** (0.10.0, the Connect protocol): the only candidate with a `.proto` schema and generated code that also runs as an ordinary HTTP/1.1 POST, and the same handlers speak gRPC. It has the fullest hardening controls (per-method size limits, a deadline policy, auth before the body is read) and can refuse unknown fields. It is nine months old, pre-1.0 with a breaking release about monthly, has one listed maintainer, is not on blessed.rs, has had one denial-of-service advisory, and buffa holds 241 lines of `unsafe` with no continuous fuzzing.
- **tarpc** (0.38.0): not HTTP, so it cannot use the forward proxy or carry a bearer header. One release in 2026. Ruled out for Workers.
- **jsonrpsee** (0.26.2): passes the proxy, but it is still JSON and adds the most dependencies (26 crates).
- **Protobuf over hand-written HTTP/1.1 routes** (axum-extra with prost): mature parts, but the schema covers messages and not the service. It is the Connect protocol without the generated code.
- **Plain HTTP with shared serde types** (axum or Topcoat routes): fewest dependencies, all on blessed.rs, and the strictest decoder, since unknown and missing fields are both refused. No schema language, and it is JSON on the wire.
- **Protobuf does not refuse malformed input by itself**: proto3 has no required fields and tolerates unknown ones, so every protobuf design needs a checked conversion into domain types, which is also where the size caps on Worker text go.
- **Waiting**: a long poll. Claude Code caps a foreground command at 10 minutes, so the Worker CLI's wait must be a bounded call that is repeated whatever the transport, and streaming would add an untested dependency on sbx.

**Recommendation.** Write the contract in `.proto` as two services (Worker and host) in one workspace crate. Carry it with the Connect protocol through connectrpc and buffa, pinned to exact versions: unary calls only, HTTP/1.1 only on Worker ports, the same handlers on the unix socket for the host CLI, and the long wait as a long poll. The cost is maturity, on the boundary that faces untrusted Workers; fuzzing our own request types and the whole service is the main mitigation. A short prototype should confirm it before an ADR. If maturity matters more than transport fit, the fallback is tonic with tonic-web from the same `.proto` files. If risk matters more than having a schema language, it is serde types in a shared crate.

**Needs a Sandbox trial.**

- Cleartext HTTP/2 (a gRPC call) to `host.docker.internal:<port>` with the proxy bypassed.
- Cleartext HTTP/2 through the forward proxy, including whether `CONNECT` to a `localhost` port is accepted.
- A POST with `Content-Type: application/proto`, an `Authorization` header and a binary body of about 1 MiB, on both paths.
- How long a held request survives on both paths (30 s to 10 min), which sets the long-poll hold time.
- Whether a chunked streaming response is delivered chunk by chunk, and for how long.
- What an in-flight request sees when the Sandbox stops and starts.
- Which proxy variables are set inside, and which path a Rust client with and without proxy support takes by default.
- Whether the injected `Authorization` swap also happens on a POST with a body.
- Whether a method and path rule on the Worker's port allows proxied requests and blocks the bypass path.
