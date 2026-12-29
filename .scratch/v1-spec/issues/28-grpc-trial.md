# gRPC trial

Type: task
Status: resolved
Blocked by: 14

## Question

[Engineering baseline](14-engineering-baseline.md) chose gRPC on tonic and prost for the Coordinator's interface ([ADR](../../../docs/adr/0010-coordinator-interface-is-grpc-on-tonic.md)). The tonic probe at [../prototypes/tonic-probe/](../prototypes/tonic-probe/) passed every check on loopback, and [Wire protocol trial](21-wire-protocol-trial.md) showed cleartext HTTP/2 reaches the host from a Sandbox on the direct path. No gRPC call has crossed that boundary yet. Create one throwaway Sandbox, run the probe's client inside it against the probe's server on the host, record what happened, and remove the Sandbox.

Creating a Sandbox and adding a network rule change sbx state on the Operator's machine, so the Operator approves the plan before it runs, as for [the sbx trial](15-sbx-trial.md).

"Direct path" means a request sent straight to `host.docker.internal:<port>` with no proxy, which is the path the tonic client takes by itself.

Checks, all on the direct path:

- A typed unary call with a bearer token, and its response with trailers.
- A 1 MiB Attachment round trip with matching hashes.
- A call the server holds for 10 minutes, with the keepalive settings the Coordinator would use. The loopback probe held for 120 seconds only.
- The refusals: no token and a wrong token on a 20 MB upload, a message over the size cap, a message with an unknown field (top level and nested) against the strict codec, and a host method on the Worker port. For each, the status the client sees and whether it ever surfaces as a transport error.
- The HTTP/2 limits the Coordinator would set (a cap on resets after protocol errors, a limit on concurrent streams, smaller flow-control windows): that ordinary calls still work with them on.
- What an in-flight held call sees when the Sandbox stops, and whether calls work at once after it starts again.
- That the client still takes the direct path with sbx's proxy variables set, as they are in every Sandbox.

If a check fails, say whether a setting fixes it. If none does, the fallback is connectrpc with buffa from the same `.proto` files, which already worked across the boundary.

Not needed: the proxy path, streaming, and anything about Topcoat.

## Answer

**Every check passed. gRPC on tonic and prost crosses the Sandbox boundary on the direct path, and the connectrpc fallback is not needed.** No setting had to be changed to make anything work.

Run on 2026-12-28 against sbx v0.57.0 on Linux x86_64, with one throwaway Sandbox, `brig-grpc-trial` (claude, no workspace, 2 CPUs, 2 GiB), and two network rules scoped to it. The client was the tonic probe's static musl binary, run inside through `sbx exec`. Two copies of the probe's server ran on the host:

- **limits** on `127.0.0.1:47911`, with the limits the Coordinator would set: a keepalive ping every 30 s with a 20 s timeout, at most 8 concurrent streams, at most 32 resets after protocol errors, flow-control windows of 65,535 bytes, at most 8 connections, and a 64 KiB size cap with 1.1 MiB for the Attachment upload.
- **defaults** on `127.0.0.1:47912`, with tonic's defaults. The token check, the strict codec and a 1.1 MiB cap were still on.

Every check ran against both. Everything below was observed unless marked. The patch to the probe, the script, the transcript and both server logs are in [../prototypes/grpc-trial/](../prototypes/grpc-trial/).

**Calls**

- A typed unary call with a bearer token worked on both servers, in about 3 ms including the connection.
- The trailers arrive. The client's response metadata carries `grpc-status: 0`, which tonic takes from the trailers, and a hand-framed `curl` call showed `grpc-status: 0` on the wire after the 50-byte body.
- A 1 MiB Attachment round-tripped with matching hashes, 21 times on each server and once more after the restart.
- The small windows cost a few milliseconds on an upload: the server handled a 1 MiB upload in 12.6 ms (median) with 65,535-byte windows and 4.6 ms with tonic's 1 MiB windows.

**The path taken**

- The client takes the direct path with the Sandbox's proxy variables as they are (`HTTP_PROXY`, `HTTPS_PROXY` and lower-case forms at `gateway.docker.internal:3128`, `host.docker.internal` not in `NO_PROXY`). It also worked with all seven proxy variables pointing at a dead port.
- All 250 requests from the Sandbox reached the servers as HTTP/2 with `:authority` `host.docker.internal:<port>`. The proxy path would have shown `localhost:<port>`.
- **Every connection arrives from `127.0.0.1`.** sbx's log calls the direct path its "transparent" proxy: it ends the Sandbox's TCP connection and opens its own to the host port. So the peer address tells the Coordinator nothing about which Sandbox is calling; the port and the token do that, as [Trust boundary and Worker auth](08-trust-boundary-and-worker-auth.md) decided.

**Held calls**

- Three calls held for 10 minutes each were all answered at 600 s, while every other check ran on other connections:
  - limits server, server pings only;
  - limits server, pings from both sides every 30 s;
  - defaults server, no pings at all. This connection carried 235 bytes in total and nothing for 10 minutes.
- So keepalive is not needed to keep a hold alive across the boundary, and switching it on does no harm.
- **Keepalive does drop a frozen caller.** A client stopped with `SIGSTOP` 3 seconds into a hold was dropped by the limits server 50 s after the call began (30 s interval plus 20 s timeout), and its handler was cancelled. The defaults server kept the frozen client's handler for 68 s, until the client was killed. The pings are answered by the client and not by sbx in the middle, which is what makes this work.

**Refusals**

For every refusal the client saw the gRPC status below. None surfaced as a transport error, in 84 refused 20 MB uploads without a valid token and 87 refused oversized messages.

| Case | Status the client sees | Runs |
| --- | --- | --- |
| No token, or a wrong token, on a small call | `Unauthenticated` | 2 per server |
| No token, or a wrong token, on a 20 MB upload | `Unauthenticated` | 42 per server |
| 1.2 MB, 3 MB or 20 MB against the 1.1 MiB cap | `OutOfRange` | 43 per server |
| 100 kB against the 64 KiB cap (limits server) | `OutOfRange` | 1 |
| Unknown field at top level | `InvalidArgument` | 1 per server |
| Unknown field in a nested message | `InvalidArgument` | 1 per server |
| Unknown field at top level of the message that has nested ones | `InvalidArgument` | 1 per server |
| Malformed protobuf | `InvalidArgument` | 1 per server |
| A host method on the Worker port, with the token | `Unimplemented` | 1 per server |
| The same without the token | `Unauthenticated` | 1 per server |

- A refused upload cost the server none of the body when the token was wrong, and one 16 KiB frame when the message was over the cap, as on loopback.
- What the server had read off the socket by the time it closed was bounded by the window: about 65.8 kB with the small windows, and between 164 kB and 1 MiB with tonic's defaults.
- The canonical forms of the same messages were accepted, and a typed message with a nested message, a map and a `oneof` round-tripped through the strict codec.

**The HTTP/2 limits**

- Every call above worked on the limits server exactly as on the defaults server. The server announced 8 concurrent streams and the 65,535-byte window.
- The limits themselves were not provoked across the boundary: no reset flood, no ninth stream, no ninth connection. Those were seen on loopback only.

**Stop and start**

- `sbx stop` returned in 0.28 s. Both servers saw the held call's connection close 130 ms after the command started, and both cancelled the handler at once, keepalive or not. The Coordinator therefore learns at once that a waiting Worker's call has gone.
- The client dies with the Sandbox and sees nothing. The `sbx exec` that ran it exits with status 143 and no output.
- The next `sbx exec` started the Sandbox and completed a call in 2.1 s in all; the call itself took 3 ms. A 1 MiB upload and a 5 s hold worked straight after, and the client binary in `/tmp` was still there.

**Seen along the way**

- `sbx create ... claude` now says "claude now ships as a kit" and attaches a kit-sourced policy with 8 network rules to the Sandbox. No earlier trial reported one for a Sandbox made without a kit. It went away with the Sandbox.
- sbx's log for the Sandbox lists requests the trial did not make, through the forward proxy: 8 to `api.anthropic.com:443`, 2 to `dhi.io:80` and 2 to `deb.debian.org:80`. Claude Code was never started by the trial. They were last seen when the Sandbox restarted, so they belong to its start-up (inferred).
- Inside the Sandbox `curl -v` printed "using HTTP/1.x" before an HTTP/2 response. The server logged that request as HTTP/2 and accepts nothing else.

**What this means**

- [The ADR](../../../docs/adr/0010-coordinator-interface-is-grpc-on-tonic.md)'s last open claim is closed, and its last consequence is reworded to say so. connectrpc is no longer a pending fallback.
- The Worker CLI needs no proxy code and no keepalive of its own to hold a 10-minute long poll.
- The keepalive values tried (30 s and 20 s) are a workable starting point for the Coordinator. They are not a decision; that belongs to the interface.

**Cleanup**

`brig-grpc-trial` is removed, and with it its two rules and the kit policy. Both servers are stopped and ports 47911 and 47912 are free. `sbx ls`, `sbx policy ls` and `sbx secret ls` match the state before the trial. No secret was stored, no setting changed and the daemon was not restarted.

**Changes from the plan**

None. The run took 10 minutes 20 seconds, not the 14 estimated.

**Not tested**

- macOS, the other supported host. sbx may route the direct path differently there.
- The limits being hit across the boundary (reset flood, stream and connection caps).
- A hold longer than 10 minutes, more than one Sandbox calling at once, and the host sleeping and waking during a hold.
- The wait with an interactive Claude session attached instead of `sbx exec`, as in the earlier trials.

## Comments

### 2026-12-28: trial plan (approved by the Operator as planned)

Host state read before planning (nothing changed): sbx v0.57.0; no Sandbox exists; one global `anthropic` secret; the default policy with no Sandbox-scoped rule. Ports 47911 and 47912 are free. Rust 1.100.1 with the `x86_64-unknown-linux-musl` target already installed; `curl`, `nghttp` and `python3` are on the host.

**Prepared so far, outside sbx**

A copy of the tonic probe in the session scratchpad, with three additions (kept as a patch, the probe in the repo is unchanged):

- The server can also serve the probe-only `ProbeService` on the Worker port, behind the token. The nested unknown-field case needs a nested message, and the Brig messages are all flat.
- The server logs each connection's peer address, each request's `:authority`, and a held handler that is dropped before it answers.
- The client can print the response metadata, which is where tonic puts the trailers.

One script, `boundary.sh`, runs every check. It was rehearsed on loopback with short holds and passed.

**What gets created**

- In sbx: one Sandbox, `brig-grpc-trial` (`sbx create --name brig-grpc-trial --memory 2g --cpus 2 claude`: no workspace, no kit), and two network rules scoped to it, `localhost:47911` and `localhost:47912`. The static client goes in with `sbx cp` to `/tmp/probe-client`. No secret is stored, no setting is changed, Claude Code is not started.
- On the host: two copies of the probe server on `127.0.0.1`, stopped by pid at the end.
  - Port 47911, "limits": server keepalive ping every 30 s (20 s timeout), at most 8 concurrent streams, at most 32 resets after protocol errors, 65,535-byte flow-control windows, at most 8 connections, a 64 KiB cap with 1.1 MiB for the Attachment upload.
  - Port 47912, "defaults": tonic's defaults, with the token check, strict codec and size cap still on.
- In this repo: this ticket's answer, and `prototypes/grpc-trial/` with the patch, the script, the transcript and both server logs.

**Checks**, each on both servers, all on the direct path (about 14 minutes in all)

- A typed unary call with a bearer token; the trailers shown twice, in the client's response metadata and on the wire with a hand-framed `curl` call.
- The same call with the Sandbox's own proxy variables, and again with every proxy variable pointing at a dead port. The server log's `:authority` shows which path was taken.
- A 1 MiB Attachment with hashes, then 20 more for timing with small and default windows.
- Three 10-minute holds, running while everything else runs: server pings only, pings from both sides, and no pings at all.
- Refusals, 20 times each where a race is possible: no token and a wrong token on a 20 MB upload; 1.2 MB, 3 MB and 20 MB against the cap; an unknown field at top level and nested; malformed bytes; a host method on the Worker port with and without the token.
- A client frozen with `SIGSTOP` during a hold: how long each server takes to drop it. This is what the keepalive is for, and it was only seen on loopback.
- `sbx stop` with a held call in flight on each server: what the host-side `sbx exec` and each server see, and how long the first call takes once `sbx exec` starts the Sandbox again.

**Cleanup**

`sbx rm --force brig-grpc-trial` (removes its two rules), servers stopped. Then compare `sbx ls`, `sbx secret ls` and `sbx policy ls` with the state above.

**Stop conditions**

If anything would need a daemon restart, a global setting or a global policy rule, or another session's Sandbox appears and would be affected, stop and report.
