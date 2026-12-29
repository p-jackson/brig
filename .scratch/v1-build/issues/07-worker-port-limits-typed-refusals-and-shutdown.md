# 07: Worker port limits, typed Refusals and the shutdown deadline

**What to build:** A Worker port is hardened as the attack surface it is. A steered Worker cannot hold the port open with connections or a stalled handshake, an oversized or malformed request is refused before it costs anything, and every Refusal reaches `brig-worker` as a status with one typed detail it can print. The Coordinator stops within a deadline even when a caller stays silent, and `brig-worker` rides out a Coordinator restart by retrying.

**Spec:** [7.3 Our own code in front of the services](../../v1-spec/spec.md#73-our-own-code-in-front-of-the-services), [7.4 Refusals](../../v1-spec/spec.md#74-refusals), [7.5 Limits](../../v1-spec/spec.md#75-limits) and [Stopping and restarting](../../v1-spec/spec.md#stopping-and-restarting).

**Blocked by:** [06](06-worker-port-answers-hello.md).

**Status:** resolved

- [x] Our own accept loop takes at most 16 connections for each Worker port, and drops a connection that has not finished its HTTP/2 handshake in 10 seconds.
- [x] The HTTP/2 constants are set explicitly: a keepalive ping every 30 seconds with a 20-second timeout, stream and connection windows of 65,535 bytes, 8 concurrent streams for each connection, and 32 resets after protocol errors.
- [x] HTTP/1.1 is refused. Compression is off, so a compressed request gets `Unimplemented`. The content type and HTTP method are checked.
- [x] The unix socket gets the same settings from the same code, with no connection cap.
- [x] A message to the Worker service over 64 KiB is refused before decoding with `OutOfRange`, tonic's own answer kept as it is.
- [x] The checks run in the spec's order, and the first failure answers: the connection cap and handshake limit, the token, the route, the protocol version, the size cap, the strict codec, then the checked conversion into domain types.
- [x] Every Refusal is a gRPC error status. A response message only ever describes acceptance.
- [x] A Refusal carries one typed detail message of ours, at most 4 KiB, with a reason from a fixed list and the field that failed when there is one. Identity, size and tonic's own unknown call carry no detail.
- [x] The kinds that can arise so far map to their statuses: identity, unknown call, version, size, malformed, try again and Coordinator's fault. `brig-worker` prints `refused: <kind>: <reason>` from the detail.
- [x] On a stop signal the listeners close, every held call is answered at once with "try again" (`Unavailable`), other calls get 5 seconds to finish, and every connection is dropped, silent ones included. A test holds a silent connection open and sees the Coordinator exit within the deadline.
- [x] The mechanism that answers held calls is tested on its own, because `Wait` and `HoldPane` do not exist yet.
- [x] `brig-worker` retries by itself on "try again" and on a lost or refused connection, pausing 1, 2, 4 and 8 seconds and then 15 seconds each time, for at most 90 seconds, and then exits 3. It retries nothing else. A test restarts the Coordinator while `brig-worker hello` is retrying and sees it accepted.
- [x] Not here: the rate limits, and the recording of Refusal rows and connection events. They come with the slice that lists Refusals.

## Comments

### 2026-12-29: built

- **The accept loop** is still tonic's server fed by a stream of ours, so tonic keeps honouring `grpc-timeout`. `connection.rs` wraps each accepted connection. The wrapper holds its place under the cap, the time left for the handshake, and a signal that ends it. tonic runs each connection in a task it never hands back, so that signal is what drops the open ones when the 5 seconds are over.
- **Over the cap** a connection is accepted and closed at once, not left waiting, so that the slice that records connection events can count it. `brig-worker` sees a lost connection and retries.
- **The handshake** is finished when the caller's preface and its whole first frame have arrived. A caller that sends only the preface is dropped at 10 seconds too.
- **The unix socket** has the handshake limit as well as the HTTP/2 constants, and the same check of method and content type.
- **The method and content type** are checked after the protocol version and before the size, which the spec's order does not place. A wrong one is malformed. `application/grpc` and `application/grpc+proto` are taken.
- **The detail** is `brig.worker.v1.Refusal`, sent as the bytes of `grpc-status-details-bin`. `brig-proto` ties each reason to its kind, status and words, and `brig-worker` prints the words from the detail, not the status message. The host half's malformed, version and Coordinator's fault answers carry it too, because they share the code. `brig` does not read it.
- **The protocol version is now 2,** because the Worker half changed.
- **tonic's own `Internal`** for a body that is not exactly one whole message is changed to malformed, or a Worker could make the Coordinator look at fault. The check is that every `Internal` of ours has a detail. So a handler must never answer a bare `Status::internal`. A message with the compressed flag set and no `grpc-encoding` header falls under this and is malformed; one that names an encoding is `Unimplemented`.
- **No Worker request has a field yet,** so the reason for a field that failed is reached only through the host half.
- **Held calls.** `hold` in `server.rs` races an answer with the stop signal, and an answer that is ready wins. It is tested alone and over a real connection with a stand-in service. The ticket that adds `Wait` has to hand its service the stop signal and remove the `expect(dead_code)`.
- **Retrying.** A pause that would end at or after 90 seconds is not begun, so when every try fails at once the last is at 75 seconds. A try still running at 90 seconds is cut off. A call that got no answer in its 30 seconds is an expired deadline and is not retried; it exits 3. "Try again" to the end prints `refused: try again: …` and exits 3.
- **A lost connection** is told from the HTTP/2 error, not from the status alone. tonic turns a reset's reason into a status code only with its `server` feature, which every test build has and the shipped `brig-worker` does not. A call that was reset is made again only when the Coordinator refused to begin it. `h2` is a direct dependency of `brig-worker` for this; it was in its tree already.
- **The tests of giving up** run in `brig-worker`'s unit tests on tokio's paused time, exit code included, because the program has no setting that shortens the wait. The CLI test covers the restart.
