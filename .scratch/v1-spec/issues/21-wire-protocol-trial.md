# Wire protocol trial

Type: task
Status: resolved
Blocked by: 17

## Question

[Typed wire protocol](17-typed-wire-protocol.md) recommends a `.proto` contract carried as ordinary HTTP/1.1 requests (the Connect protocol), with a long poll for the wait on the Operator. Its findings rest on facts about sbx's route from a Sandbox to the host that only plain HTTP/1.1 GET requests have proven. Create one throwaway Sandbox, check the facts below against a small host listener, record what happened, and remove the Sandbox.

Creating a Sandbox and adding a network rule change sbx state on the Operator's machine, so the Operator approves the plan before it runs, as for [the sbx trial](15-sbx-trial.md).

Needed whichever protocol is chosen:

- A POST with `Content-Type: application/proto`, an `Authorization` header and a binary body of about 1 MiB, through the proxy and with the proxy bypassed.
- How long a held request survives on both paths (30 seconds to 10 minutes), which sets how long a long poll may hold.
- What an in-flight request sees when the Sandbox stops and starts.
- Which proxy variables are set inside, and which path a Rust HTTP client with and without proxy support takes by default.
- Whether a chunked streaming response arrives chunk by chunk, and for how long.

Needed only if gRPC proper stays a candidate:

- Cleartext HTTP/2 to `host.docker.internal:<port>` with the proxy bypassed.
- Cleartext HTTP/2 through the proxy, including whether `CONNECT` to a `localhost` port is accepted.

The findings also suggest a short prototype of the recommended crates (connectrpc with buffa) before the choice is recorded. If the Operator wants it, a throwaway client and server exchanging one call across the Sandbox boundary can be part of this trial.

[Trust boundary and Worker auth](08-trust-boundary-and-worker-auth.md) settled that a Worker holds a readable token and has its own port, so the two trial items about proxy-injected secrets and method or path rules are not needed.

## Answer

Run on 2026-12-28 against sbx v0.57.0 with one throwaway Sandbox, `brig-wire-trial` (claude, no workspace, no kit), and two network rules scoped to it (`localhost:47781` and `localhost:47782`). Port 47783 had a listener and no rule, as the control. Everything below was observed unless marked. The programs and logs are kept at [../prototypes/wire-trial/](../prototypes/wire-trial/): `transport/` is the listener and the two small clients, `connectrpc/` is the prototype of the recommended crates, `logs/` holds the raw output. Claude Code was never started in the Sandbox.

"Proxy path" means a request sent to sbx's HTTP proxy; "direct path" means a request sent straight to `host.docker.internal:<port>` with no proxy.

**Proxy environment and default path**

- Inside, `HTTP_PROXY`, `HTTPS_PROXY` and their lower-case forms are `http://gateway.docker.internal:3128`. `NO_PROXY` is `localhost,127.0.0.1,::1,gateway.docker.internal`, so `host.docker.internal` is not exempt.
- A client that reads the environment (reqwest, curl) therefore takes the proxy path by default. A client with no proxy support (bare hyper, and connectrpc's own client) takes the direct path.
- `host.docker.internal` resolves to `169.254.1.1` (and `fe80::1`).
- The proxy does not pass a request through; it sends a new one. The host sees `Host: localhost:<port>` instead of `host.docker.internal:<port>`, an added `Accept-Encoding: gzip`, and `User-Agent: Go-http-client/1.1` when the client sent none. Response header names come back re-cased. `Authorization`, `Content-Type` and `Connect-Protocol-Version` arrive unchanged.
- Both paths are held to the policy. On the port with no rule the proxy path got HTTP 403, a `CONNECT` got 200 and then 403 inside the tunnel, and the direct path got an empty reply.

**An RPC-shaped request**

- A POST with `Content-Type: application/proto`, an `Authorization` header and a random binary body arrived byte for byte and was returned byte for byte on both paths, at 1 MiB, 8 MiB and 32 MiB (0.04 s to 0.5 s). No size limit was found.

**Held requests**

- Requests answered after 30 s, 60 s, 5 min and 10 min all came back with HTTP 200 on both paths. Two more were still alive at 10 min 7 s when the stop check cut them. Nothing longer was measured.
- `egress.stalledConnectionTimeoutSeconds` (30 by default) did not cut an idle held request.
- So a long poll may hold for as long as Claude Code allows a foreground command (10 minutes), on either path.

**Streaming**

- On the direct path a chunked response delivered each chunk as it was sent, every 5 s for 5 min.
- On the proxy path the same stream arrived all at once when it ended, 5 minutes late. The proxy holds response data until a buffer of a few kilobytes fills or the response ends: with 5 kB and 70 kB chunks, the tail of each chunk waited for the next one. `Accept-Encoding: identity` and `X-Accel-Buffering: no` changed nothing.
- So server-push of small messages does not work through the proxy. Unary calls are unaffected, since their response ends at once.

**Stop and start**

- `sbx stop` returned in 0.3 s, and the host listener saw both in-flight held requests (one per path) drop within about 130 ms. The client inside dies with the Sandbox, so it sees nothing.
- After the next `sbx exec` started it again (about 2 s), requests on both paths worked at once. Files in `/tmp` inside survived.
- **A held request does not keep a Sandbox up.** One started by a detached process was dropped when the Sandbox stopped 31 s after the last `sbx exec` ended. A waiting Worker's long poll lives only as long as something is attached to its Sandbox. Whether an interactive Claude session counts was not tested here, as in [the sbx trial](15-sbx-trial.md).

**Cleartext HTTP/2**

- Direct path, prior knowledge: reaches the host as HTTP/2.
- Proxy path as an ordinary forward request: reaches the host, downgraded to HTTP/1.1.
- Proxy path with `CONNECT` to `host.docker.internal:47781` or to `localhost:47781`: the tunnel opens and HTTP/2 inside it reaches the host as HTTP/2.
- An HTTP/1.1 `Upgrade: h2c` request is answered as HTTP/1.1 (the listener does not upgrade).
- So gRPC proper is available at the transport level, most simply on the direct path, which is the one a client without proxy support takes anyway. No gRPC call with trailers was made; the connection is HTTP/2 from end to end on those two routes, so nothing sits between that could drop them (inferred).

**Prototype of connectrpc 0.10.0 with buffa 0.9.2**

Built by a subagent on the host and tested there on loopback; I then ran its client inside the Sandbox against its server on `127.0.0.1:47782`. Items marked "loopback" were seen only on the host.

- **Across the boundary, on both paths, all of this worked:** a typed unary call; a 1 MiB attachment with matching hashes; a call the server held for 5 s and for 120 s; a missing token refused as `unauthenticated` with none of the body read; a body over the method's limit refused as `resource_exhausted` after about 2.2 MB of 3 MB or 20 MB had been read; a message with an unknown field refused as `invalid_argument`; and a host-only method on the Worker port refused as `unimplemented`. The host CLI's call over a unix socket worked. HTTP/2 prior knowledge to the Worker port failed, as intended.
- **Code generation needs neither `protoc` nor `buf`.** A 26-line `build.rs` compiles the `.proto` files with the pure-Rust `protox` crate and hands the descriptor set to `connectrpc-build`. It worked first time and closes a "not checked" item in the research.
- **The Worker CLI builds as a static musl binary** (3.2 MB) with the stock toolchain and ran in the Sandbox unchanged.
- **HTTP/1.1 only takes hand-written serving** (52 lines driving hyper's HTTP/1 connection builder). The crate's built-in server always offers HTTP/2. Leaving its `server` feature off keeps the `h2` crate out of the server binary altogether, but also drops the built-in connection limits and graceful shutdown, which then have to be written by hand.
- **gRPC and gRPC-Web framing cannot be switched off.** With JSON off and HTTP/1.1 only, a request with `Content-Type: application/grpc` was still accepted and answered (seen across the boundary). A 12-line content-type allowlist in front of the service refuses them (loopback).
- **Refusing unknown fields is not built in.** A 13-line interceptor covers every method but leans on two functions marked `#[doc(hidden)]` in 0.10.0; the public route is a 10-line helper that each handler has to call.
- **The token check belongs in front of the service, not in the crate's head hook.** With the hook, a request with an unsupported content type is answered before the hook runs, and its 2 MB body was read first (loopback). A tower layer in front fixed that.
- **A proxy-aware client is small**: 83 lines for one transport that does direct, forward proxy and unix socket. Only needed if the Worker CLI must take the proxy path.
- **An early refusal can surface as a transport error.** On loopback, a 2 MB or 20 MB upload refused before its body was read sometimes reached the client as `unavailable`, because the server closed while the client was still writing. Across the Sandbox boundary all six such cases returned the right code, but it is a race, so the Worker CLI should check sizes before sending.
- **Cargo feature unification bites.** Building the whole workspace at once turned HTTP/2 back on in the server, because the client crate enables it. The real workspace needs a check for this.
- **Weight**: 126 packages in `Cargo.lock` including build-time ones; a clean release build took 43 s; the server is 1.9 MB.
- buffa 0.10.0 came out on 2026-12-25, and connectrpc 0.10.0 still requires buffa 0.9.
- Not done, by the Operator's choice of scope: a Topcoat page in the same process, and a fuzz target.

**What this means for the protocol choice** (the choice itself is [Engineering baseline](14-engineering-baseline.md)'s)

- Transport no longer sorts the candidates. Connect over HTTP/1.1, gRPC proper over cleartext HTTP/2 and plain HTTP all cross the boundary on the direct path. The research's reason for preferring connectrpc (it is the only schema-first option that fits a transport proven to work) has gone; what is left is its hardening controls and keeping HTTP/2 off the Worker ports, against tonic and prost's maturity.
- The direct path is the simpler one for the Worker CLI: no proxy code, no rewritten headers, no buffering. [Trust boundary and Worker auth](08-trust-boundary-and-worker-auth.md) already removed the reasons to take the proxy path (an injected token, method and path rules).
- A long poll works whichever protocol is chosen; streaming works only on the direct path.
- The recommended crates do what the research said, with four pieces of our own code in front of them: HTTP/1.1-only serving, a content-type allowlist, the token check, and the unknown-field refusal.

**Cleanup and what is left**

- `brig-wire-trial` and its two rules are removed, and both listeners are stopped. No secret was stored, no setting changed and the daemon was not restarted.
- Left behind: the Rust target `x86_64-unknown-linux-musl` on the host (as planned), and build output in the session scratchpad.
- Other sessions' trials were running throughout. `brig-herdr-trial` was removed by its own session; at the end `brig-prov-a`, `sbx-kit-builder` and their secrets were present and were not touched.

**Changes from the plan**

- A second copy of the listener ran on 47782 for two minutes to probe the proxy's buffering, before the prototype used that port.
- Two 15-minute held requests, started as insurance, became the in-flight requests of the stop check.

**Not tested**

A real gRPC call with trailers; a held request longer than 10 minutes; the wait with an interactive Claude session attached instead of `sbx exec`; the allowlist and layer-placed token check across the boundary (loopback only); unknown fields nested inside a sub-message; many Workers calling at once; the prototype's connection cap.

## Comments

### 2026-12-28: trial plan (approved by the Operator, with check G as "one call plus refusals")

Host state read before planning (nothing changed): sbx v0.57.0; one Sandbox exists, `brig-herdr-trial`, which belongs to the [herdr trial](24-herdr-trial.md) running in another session and is not touched; one global `anthropic` secret; default policy plus that Sandbox's kit rule; `secret.allowPlaintextHTTP=none`; `egress.stalledConnectionTimeoutSeconds=30` (closes an outbound connection whose remote end stops acknowledging data, which is not the same as an idle held request, but the held-request check will show whether it bites). Ports 47781 to 47783 are free. Rust 1.100.1 with only the `x86_64-unknown-linux-gnu` target; no `protoc`, no `buf`. connectrpc is at 0.10.0 and buffa at 0.10.0 (released 2026-12-25; connectrpc 0.10.0 still depends on buffa 0.9).

**What gets created**

- In the session scratchpad (outside this repo): a small Rust listener on `127.0.0.1:47781` that speaks HTTP/1.1 and cleartext HTTP/2 and logs the version, headers and body hash of every request, with routes that echo a body, hold a request for a given time, and send a chunk every few seconds; two tiny Rust clients, one on bare hyper (no proxy support) and one on reqwest (reads the proxy variables), built static for the Sandbox.
- On the host toolchain: `rustup target add x86_64-unknown-linux-musl`, so the clients run whatever libc the Sandbox has. It stays installed; `brig-worker` will need it anyway.
- In sbx: one Sandbox, `brig-wire-trial` (claude, no workspace, no kit, `--memory 2g --cpus 2`), and network rules scoped to it for `localhost:47781` and `localhost:47782`. Port 47783 gets no rule, as the control. Binaries go in with `sbx cp`. No kit means no kit builder. No secret is stored and no setting is changed.
- In this repo: this ticket's answer, and the trial programs under `prototypes/wire-trial/` so the results can be reproduced.

**Checks**

- A. Proxy environment: which proxy variables are set inside; which path the hyper client and the reqwest client each take by default (the listener sees `Host: localhost:<port>` through the proxy and `Host: host.docker.internal:<port>` on the bypass).
- B. An RPC-shaped request: a POST with `Content-Type: application/proto`, an `Authorization` header and a 1 MiB random body, echoed back, on both paths. Compare hashes each way and record any header the proxy adds, drops or rewrites. Then 8 MiB and 32 MiB to look for a size limit.
- C. Held requests: answered after 30 s, 60 s, 5 min and 10 min, on both paths, run side by side (about 11 minutes).
- D. Streaming: a chunked response with a line every 5 s for 5 min on both paths, timestamped on arrival, to see whether the proxy buffers.
- E. Stop and start: a held request in flight when the Sandbox is stopped (`sbx stop`), what the client and the listener each see, and whether a request made after `sbx exec` restarts it works at once. Also whether a held request from a detached process keeps the Sandbox up past its 30 seconds.
- F. Cleartext HTTP/2, kept in because it costs two commands and settles whether gRPC proper is available at all: `curl --http2-prior-knowledge` with the proxy bypassed; then through the proxy, both as a plain forward request and with `--proxytunnel` (`CONNECT localhost:47781` and `CONNECT host.docker.internal:47781`).
- G. Prototype of the recommended crates, if the Operator wants it (see the question below): a `.proto` with a Worker service, generated with connectrpc-build 0.10.0 and buffa 0.9 pinned; a server on `127.0.0.1:47782` serving HTTP/1.1 only; a `brig-worker`-shaped client inside the Sandbox making a unary call with a bearer token on both paths, and a long-poll call that the server holds.

Not run, because [Trust boundary and Worker auth](08-trust-boundary-and-worker-auth.md) made them moot: the proxy-injected `Authorization` swap on a POST, and method or path rules on the Worker's port.

**Cleanup**

`sbx rm --force brig-wire-trial` (removes its scoped rules), listener stopped. Then compare `sbx ls`, `sbx secret ls`, `sbx policy ls` and the settings with the state above. The claude image is already in sbx's cache.

**Stop conditions**

If anything would need a daemon restart, a change to a global setting or global policy, or touching `brig-herdr-trial`, stop and report instead of working around it.
