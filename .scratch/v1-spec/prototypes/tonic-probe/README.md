# tonic + prost probe

A throwaway gRPC prototype built to compare `tonic` + `prost` with the `connectrpc` + `buffa` prototype in [../wire-trial/connectrpc/](../wire-trial/connectrpc/), on the checks from [ticket 21](../../issues/21-wire-protocol-trial.md). Nothing here is product code.

Run on 2026-12-28 on the host only: loopback TCP and unix sockets, no Sandbox, no sbx. Rust 1.100.1, no `protoc`, no `buf`.

## What is here

| Path | What |
| --- | --- |
| `brig-proto/` | The two Brig `.proto` files, byte-identical to the connectrpc prototype's, plus `proto/probe/v1/canon.proto` (added, probe-only: a request with a nested message, map, oneof). `build.rs` generates with protox. `src/strict.rs` is the unknown-field refusal. |
| `probe-server/` | Coordinator stand-in: Worker service on a TCP port, Host service on a unix socket. `auth.rs` token check, `split.rs` path routing without axum, `log.rs` instrumentation, `fuzz_shapes.rs` harness-shaped functions. |
| `probe-client/` | Worker CLI / host CLI stand-in on tonic's own channel. `raw.rs` sends hand-encoded message bytes. |
| `run/build.sh`, `run/transcript-build.txt` | Builds and weight measurements (checks 1, 13, 14), unit tests (7, 11). |
| `run/trial.sh`, `run/transcript.txt` | Every runtime check, with the server log of each phase. |
| `run/resetflood.py`, `run/idleconn.py` | Two raw-socket probes used by `trial.sh`. |

Pinned: tonic 0.14.11, tonic-prost 0.14.11, tonic-prost-build 0.14.11, prost 0.14.6, protox 0.10.0. Resolved underneath: hyper 1.13.1, hyper-util 0.1.22, h2 0.4.21, tower 0.5.3, tokio 1.55.1.

Cargo features enabled (every crate with `default-features = false`):

- `tonic`: `codegen` in `brig-proto`; `server` + `codegen` in the server; `channel` + `codegen` in the client. Optional `router` (axum) only with `probe-server --features router`. No TLS, no gzip/deflate/zstd.
- `prost`: `derive`, `std`. (`tonic-prost` asks for prost's defaults anyway, which are the same two.)
- `tonic-prost`: none. `tonic-prost-build`: none (its default `transport` feature is off, so generated clients have no `connect()` and the contract crate needs no transport).

## Rerun

The scripts build into `./target` and `./bin` next to themselves, so copy this directory out of the repo first.

```
cp -r <this directory> /some/scratch/tonic-probe && cd /some/scratch/tonic-probe
run/build.sh > run/transcript-build.txt 2>&1     # about 2 minutes, crates already downloaded
run/trial.sh > run/transcript.txt 2>&1           # under 3 minutes
```

Needs the `x86_64-unknown-linux-musl` target, `curl`, `nghttp`, `python3`. Uses `127.0.0.1:47901`-`47903` and expects nothing on `47999`. `trial.sh` stops everything it starts by pid and prints a count of survivors (0 in the kept transcript).

## Findings

Marks: **O** observed in the transcripts; **S** read in the pinned sources, not exercised; **I** inferred; **N** not done. "Code" is non-blank, non-comment lines of ours. "Phase" letters refer to `run/transcript.txt`.

Two byte counts are reported for refusals. *Polled* is what the service pulled out of the request body. *Socket* is what the connection had read from the kernel by the time it closed, HTTP/2 frames included: this is hyper/h2 filling the flow-control window whether or not anyone asks for the data.

| # | Check | Result | Mark | Code | connectrpc prototype (ticket 21) |
| --- | --- | --- | --- | --- | --- |
| 1 | Codegen without protoc | `protox::compile` returns a `prost_types::FileDescriptorSet`; `tonic_prost_build::configure().compile_fds(set)` takes it directly. Worked first time. 35 of the 120 lock entries are build-only. | O | 12 (`build.rs`, 20 with comments; one of the 12 names the strict codec, one is a probe-only map option) + 1 `include!` | 26-line `build.rs`, worked first time |
| 2 | Typed unary call, bearer token, TCP h2c prior knowledge | Works. Token is one metadata insert on the request. | O (A1) | 3 connect, 3 token | Worked, also across the Sandbox boundary |
| 2 | Host service over a unix socket | Works. tonic's `Endpoint` accepts `unix:/path` itself; the server takes a `UnixListener` through `serve_with_incoming`. | O (A3) | 0 client, about 5 server | Worked, with an 83-line hand-written transport |
| 2 | Proxy variables ignored | Call succeeds with `HTTP_PROXY`, `http_proxy`, `HTTPS_PROXY`, `https_proxy`, `ALL_PROXY`, `all_proxy`, `grpc_proxy` all at a dead port. None of those names appears in the client binary. | O (A2, build) | 0 | Its own client also has no proxy support |
| 3 | 1 MiB attachment | Round trip, hashes match, 7 ms. | O (A4) | - | Same |
| 4 | Held call | 5 s and 120 s both answered, on TCP and on the unix socket, with every timeout and keepalive at its default. See "Holds" below for the settings. 10 minutes not run. | O (A5, F1); 10 min I | 0 | 5 s and 120 s worked |
| 5 | Token check before the body, tower layer | No token or wrong token with a 20 MB body: client got `Unauthenticated` in 42 of 42 runs, never a transport error. Polled: 0 bytes every time. Socket: about 1,049,350 bytes (the 1 MiB window); 65,743 with the windows lowered to 65,535. | O (A6, W) | 17 check + 36 layer | `unauthenticated`, none of the body read; but on loopback the client sometimes saw `unavailable` |
| 5 | Same, tonic interceptor | Same status and same byte counts, 21 of 21, both attached to the service and server-wide via `InterceptorLayer`. One difference: attached to the service *behind tonic's router*, a tokenless call to a path no service claims gets `Unimplemented`, not `Unauthenticated`. | O (B, B2, I2) | 5 closure + 1 to attach | Head hook ran after content negotiation, so a 2 MB body was read first; a layer fixed it |
| 6 | Size cap before decoding | `max_decoding_message_size(1150976)`: 1.2 MB, 3 MB and 20 MB all refused as **`OutOfRange`** ("decoded message length too large"), 43 of 43, never a transport error. Polled: 16,384 bytes (one DATA frame; tonic refuses on the 5-byte prefix). Socket: about 1 MiB; 65,762 with lowered windows. | O (A7, W) | 1 | `resource_exhausted` after about 2.2 MB read; sometimes `unavailable` |
| 6 | Cap per method | No. The cap is a field of the generated service struct, applied to every method. Smallest workaround found: two instances of the generated service with different caps and a path split in front (64 KiB default, 1.1 MiB for `AddAttachment`): works. | O (D); "no" is S | 35 (`split.rs`) + 5 | Built in (`with_route_limits`) |
| 7 | Unknown fields, stock prost | Accepted silently and dropped, at top level and nested. prost 0.14.6, prost-derive and prost-build contain no option to keep or reject them. | O (C); "no option" is S | - | Not built in either; 13-line interceptor on two `#[doc(hidden)]` functions, or a 10-line helper per handler |
| 7 | Re-encode and compare | Holds for unknown fields, top level, nested and in repeated nested messages. Done once for every method in a custom `Codec` named by `codec_path` in `build.rs`; public API only. See "The refusal" below for what else it refuses. | O (A8, unit tests) | 7 check + 30 codec + 1 in `build.rs` | Refused as `invalid_argument`; nested not tested |
| 8 | Host method on the Worker port | `Unimplemented` (empty message) with the token, `Unauthenticated` without. The Worker listener is given the Worker service alone; nothing else is constructed for it. | O (A9) | 0 | `unimplemented` |
| 9 | HTTP/1.1 on the Worker port | No HTTP response at all: the server writes its 27-byte HTTP/2 SETTINGS frame and resets the connection. `accept_http1` is `false` by default; with `true` the same POST is answered over HTTP/1.1. `Upgrade: h2c` is not honoured. | O (A10, H); default also S | 0 | The reverse problem: HTTP/1.1-only took 52 lines of hand-written serving |
| 10 | Serving knobs | See "Knobs" below. All of them survive `serve_with_incoming` except `tcp_nodelay` and `tcp_keepalive*`. No connection cap or rate limit is built in. A cap of 2 in our own accept loop made a third connection wait 3.5 s for a slot. | O (A12, E, F, G, H, W, J2); nodelay S | 30 accept loop + about 45 for an IO wrapper that carries the permit | Built-in server has limits and shutdown, lost with its `server` feature off; cap not tested |
| 11 | Fuzz entry points | (a) `<NextTaskRequest as prost::Message>::decode(&[u8])`, which is exactly what `tonic_prost::ProstDecoder::decode` calls. (b) `tonic::codec::Streaming::new_request(decoder, body, None, Some(cap))` then `.message().await`, which is what `tonic::server::Grpc` runs for a unary request (5-byte prefix, cap, decoder). (c) The generated `WorkerServiceServer` called as a tower `Service` on an `http::Request`, for path matching through to the handler. All three compile and ran once. | O (unit test); no fuzzer run: N | 3 for (a), 8 for (b), 13 for (c) | Not done |
| 12 | Graceful shutdown | `serve_with_incoming_shutdown` on both listeners. On SIGTERM 1 s into two 5 s holds: both listeners refused new connections at once, both calls completed at 5 s, process exited 0. The unix socket file is left behind. No drain deadline exists, so a 10-minute hold delays exit by up to 10 minutes. | O (A13); no deadline S | about 12 | Had to be hand-written with the `server` feature off |
| 13 | Weight | `Cargo.lock`: 120 packages, 114 without the optional axum feature. Clean release build of the workspace: 25 s (108 crates, 12 cores, crates downloaded). Server 2,620,416 bytes; 2,799,912 with `router`. Static musl client 2,364,112 bytes, static-pie, stock toolchain. | O (build) | - | 126 packages, 43 s, server 1.9 MB, musl client 3.2 MB |
| 13 | axum and h2 | h2 is always in the server graph (hyper needs it). axum is there only with tonic's `router` feature. Without it the server works: one tower service goes straight to `serve_with_incoming`; more than one service on a listener needs your own path split. | O (build, I) | 35 (`split.rs`) | - |
| 14 | Feature unification | Differs. Building the workspace at once adds tonic's `channel`, hyper's `client`, `hyper-timeout` and eight more tower features to the server (+36 kB) and tonic's `server`, hyper's `server` and tokio's multi-thread runtime and signals to the client (+221 kB). Nothing about what the server serves changes. | O (build) | - | Turned HTTP/2 back on in the server |

### Holds (check 4)

What can end a held call, with the default in the pinned versions:

| Setting | Default | Effect |
| --- | --- | --- |
| `Server::timeout` | not set | **O (E):** 3 s against a 5 s hold: client gets `Cancelled`, "Timeout expired", and the handler is dropped. It is one value per `Server`, so per listener, not per method **(S)**. |
| `grpc-timeout` from the client (`Request::set_timeout`) | not sent | **O (E2):** enforced by the server even with no server timeout. Same `Cancelled`. A caller can shorten a hold, not lengthen it. |
| `Endpoint::timeout` (client only) | not set | **O (E2):** same `Cancelled`. |
| Server HTTP/2 keepalive (`http2_keepalive_interval`, `http2_keepalive_timeout`) | off; timeout 20 s | **O (F):** not needed to keep a hold alive. A 120 s hold exchanged no bytes at all (226 bytes read, total) and survived. With pings on (5 s, and 10 s from the client) it also survived. What pings buy is dropping a dead peer: a client frozen with SIGSTOP was cut after 25 s (interval + timeout) and its handler dropped. Without pings the frozen client's handler ran the full 120 s. |
| Client HTTP/2 keepalive (`http2_keep_alive_interval`, `keep_alive_timeout`, `keep_alive_while_idle`) | off; 20 s; false | **S.** A held call is an open stream, so pings flow during it without `keep_alive_while_idle`. |
| `max_connection_age`, `tcp_keepalive` | not set | **S.** `tcp_keepalive` is ignored on a listener you accept yourself. |

A 10-minute hold was not run. Nothing in the default configuration has a timer that could fire **(I)**.

### The refusal (check 7)

`decode_canonical` in `brig-proto/src/strict.rs`: decode, re-encode, refuse if the bytes differ. It is sound for unknown fields because prost's encoder writes known fields only.

It also refuses, all **O** (unit-test table in `transcript-build.txt`): fields out of numeric order; a proto3 scalar or string written with its default value; a packable repeated field sent unpacked or as two packed runs; a non-minimal varint; a field written twice; a nested message sent in two pieces; a map entry with value before key or with an empty value written out.

Does a prost client produce bytes it refuses? Two cases found, both **O**:

- **Maps.** prost's default map type is `HashMap`. An 8-entry map encoded by prost was refused 200 times in 200, because the two sides iterate in different orders. Generated as `BTreeMap` (`btree_map` in `build.rs`): 0 in 200.
- **A oneof whose field numbers straddle another field.** prost writes the oneof at the position of its lowest number, so `late = 10` goes before `between = 8`. prost to prost agrees and is accepted. The same message in numeric order, which is what other protobuf implementations write, is refused.

Otherwise prost's own output for the test message was accepted. The Brig messages have no maps, oneofs or repeated scalars today.

Where it can live: a custom `Codec` is the one place that sees both the bytes and the type for every method. A handler cannot do it (it only gets the decoded message). A tower layer over the raw body would need its own path-to-type table **(I, not built)**. `codec_path` applies to generated clients too, so a client built from the same crate checks responses the same way; here a runtime switch leaves it off in the client.

Cost: one extra encode of each request (1 MiB for an attachment) and a compare.

### Knobs (check 10)

`Server::builder()` in tonic 0.14.11, with what a default server does. **O** = seen in the SETTINGS frame with `nghttp` or by behaviour; the rest **S**.

| Knob | Default | Note |
| --- | --- | --- |
| `max_concurrent_streams` | none: no limit announced | **O.** hyper's own default is 200; tonic passes `None` and removes it. Announced as 8 when set. |
| `http2_max_local_error_reset_streams` | none: **no limit** | **O (J, J2).** h2 and hyper default to 1024; tonic passes `None`, which switches the limit off. 3000 malformed requests on one connection drew 3000 RST_STREAM and no GOAWAY. With `Some(1024)`: GOAWAY `ENHANCE_YOUR_CALM` after 1024. |
| `http2_max_pending_accept_reset_streams` | none: h2's 20 applies | S |
| `http2_max_header_list_size` | 16,384 | O |
| `max_frame_size` | 16,384 | O |
| `initial_stream_window_size`, `initial_connection_window_size` | 1 MiB each | **O.** These bound what a refused upload costs (rows 5 and 6). |
| `concurrency_limit_per_connection`, `load_shed` | none, off | S. Per connection, not global. |
| `timeout` | none | O |
| `http2_keepalive_interval` / `_timeout` | off / 20 s | O |
| `max_connection_age` / `_grace` | none | S |
| `accept_http1` | false | O |
| `tcp_nodelay`, `tcp_keepalive*` | true, off | S. Ignored by `serve_with_incoming`; set on the socket yourself. |
| Connection cap, rate limit | not offered | Tower layers see requests, not connections, so a connection cap has to sit in the accept loop **(O for the accept loop, I for the rest)**. |

Idle connections **(O, F3)**: a connection that never sends a byte was still open after 60 s on both servers, keepalive or not. One that completes the HTTP/2 handshake and goes quiet is closed after 25 s only if server keepalive is on. With a connection cap, silent connections therefore hold slots until something of ours closes them.

### Malformed input

All **O (A11, C)**, all answered as gRPC statuses over HTTP 200:

- Malformed protobuf: `Internal` from stock tonic-prost (`InvalidArgument` here only because the strict codec maps it).
- Compressed flag set, or a flag other than 0 or 1: `Internal`. Length prefix longer than the body, or an empty body: `Internal`. Two messages in a unary call: `Internal`. Length prefix past the cap: `OutOfRange`.
- **Content type and method are not checked.** `application/proto`, `application/grpc-web` and a GET, each with a gRPC-framed body, were all served as a normal call.

## Surprises not asked about

1. tonic's defaults are weaker than hyper's for an untrusted peer: no concurrent-stream limit and no cap on protocol-error resets (Knobs, first two rows). Both have to be set explicitly.
2. The status codes are not the obvious ones: over the size cap is `OutOfRange`, not `ResourceExhausted`; every expired deadline is `Cancelled`, not `DeadlineExceeded`; malformed protobuf is `Internal`.
3. The server accepts any content type and any HTTP method as gRPC.
4. A silent connection is never dropped.
5. A per-service interceptor behind tonic's router lets a caller with no token tell claimed paths from unclaimed ones. A layer in front of everything does not.
6. A hand-written layer that builds its own refusal cannot wrap a tonic interceptor directly: the interceptor's response body type has no `Default`, so the layer re-wraps the body (5 lines in `auth.rs`).
7. An early refusal never surfaced as a transport error in 130 refused uploads, where the connectrpc prototype saw `unavailable` on loopback. On HTTP/2 the server answers and resets the one stream instead of closing the connection **(I for the reason)**.
8. hyper's HTTP/1 code is compiled into the server even though it is never served (`hyper` shows `http1` in the feature list).

## Not done

A fuzzer run. A 10-minute hold. Anything across the Sandbox boundary or through sbx's proxy. Many clients at once. `max_connection_age`. A raw-body layer for the refusal. The per-method cap through axum routes instead of the hand-written split.
