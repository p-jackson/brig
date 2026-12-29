# 07: Worker port limits, typed Refusals and the shutdown deadline

**What to build:** A Worker port is hardened as the attack surface it is. A steered Worker cannot hold the port open with connections or a stalled handshake, an oversized or malformed request is refused before it costs anything, and every Refusal reaches `brig-worker` as a status with one typed detail it can print. The Coordinator stops within a deadline even when a caller stays silent, and `brig-worker` rides out a Coordinator restart by retrying.

**Spec:** [7.3 Our own code in front of the services](../../v1-spec/spec.md#73-our-own-code-in-front-of-the-services), [7.4 Refusals](../../v1-spec/spec.md#74-refusals), [7.5 Limits](../../v1-spec/spec.md#75-limits) and [Stopping and restarting](../../v1-spec/spec.md#stopping-and-restarting).

**Blocked by:** [06](06-worker-port-answers-hello.md).

**Status:** ready-for-agent

- [ ] Our own accept loop takes at most 16 connections for each Worker port, and drops a connection that has not finished its HTTP/2 handshake in 10 seconds.
- [ ] The HTTP/2 constants are set explicitly: a keepalive ping every 30 seconds with a 20-second timeout, stream and connection windows of 65,535 bytes, 8 concurrent streams for each connection, and 32 resets after protocol errors.
- [ ] HTTP/1.1 is refused. Compression is off, so a compressed request gets `Unimplemented`. The content type and HTTP method are checked.
- [ ] The unix socket gets the same settings from the same code, with no connection cap.
- [ ] A message to the Worker service over 64 KiB is refused before decoding with `OutOfRange`, tonic's own answer kept as it is.
- [ ] The checks run in the spec's order, and the first failure answers: the connection cap and handshake limit, the token, the route, the protocol version, the size cap, the strict codec, then the checked conversion into domain types.
- [ ] Every Refusal is a gRPC error status. A response message only ever describes acceptance.
- [ ] A Refusal carries one typed detail message of ours, at most 4 KiB, with a reason from a fixed list and the field that failed when there is one. Identity, size and tonic's own unknown call carry no detail.
- [ ] The kinds that can arise so far map to their statuses: identity, unknown call, version, size, malformed, try again and Coordinator's fault. `brig-worker` prints `refused: <kind>: <reason>` from the detail.
- [ ] On a stop signal the listeners close, every held call is answered at once with "try again" (`Unavailable`), other calls get 5 seconds to finish, and every connection is dropped, silent ones included. A test holds a silent connection open and sees the Coordinator exit within the deadline.
- [ ] The mechanism that answers held calls is tested on its own, because `Wait` and `HoldPane` do not exist yet.
- [ ] `brig-worker` retries by itself on "try again" and on a lost or refused connection, pausing 1, 2, 4 and 8 seconds and then 15 seconds each time, for at most 90 seconds, and then exits 3. It retries nothing else. A test restarts the Coordinator while `brig-worker hello` is retrying and sees it accepted.
- [ ] Not here: the rate limits, and the recording of Refusal rows and connection events. They come with the slice that lists Refusals.
