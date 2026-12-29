# 06: A Worker port answers `brig-worker hello`

**What to build:** A registered Worker has its own listening port and its own token, and `brig-worker hello` run with that address and token is answered with the Worker's name. A token alone or a reachable port alone gets nothing. This is the first path through the Worker half: the Worker's record, the port, the token check ahead of routing, the Worker service and the Worker CLI. Workers are registered here by a Coordinator function; `brig worker add` and the host calls around it come later.

**Spec:** [Worker identity](../../v1-spec/spec.md#worker-identity), [Listeners](../../v1-spec/spec.md#listeners), [7.1 Worker half](../../v1-spec/spec.md#71-worker-half), [7.3 Our own code in front of the services](../../v1-spec/spec.md#73-our-own-code-in-front-of-the-services), [9.1 The commands](../../v1-spec/spec.md#91-the-commands) and [ADR 0002](../../../docs/adr/0002-worker-identified-by-token-and-port.md).

**Blocked by:** [05](05-database-migrations-and-injected-clock.md).

**Status:** resolved

- [x] Registering a Worker is a function in `brig-coordinator` that returns the token and port and makes the Worker pending. Confirming it makes it live. The Worker's record holds its name, Repository or none, token hash, port, `brig-worker` version and kit hash.
- [x] The token is 256 random bits from the operating system. Only its SHA-256 hash is stored, and the compare is constant-time. Hash and compare live in `brig-domain`.
- [x] A new Worker takes the lowest free port in the `worker_ports` range, on `127.0.0.1` with no TLS. `os` asks the operating system. The port is stored and stays the Worker's.
- [x] The Coordinator opens a listener for each stored Worker when it starts, and for a Worker registered while it runs.
- [x] A stored port that is taken when the Coordinator starts does not stop it. That Worker's standing is "port taken", with the port number. A Worker's standing is one field from one function: pending, port taken or live.
- [x] The token check runs ahead of all routing. No token, a wrong token and another Worker's token each get `Unauthenticated`, with the same answer for a path that exists and one that does not.
- [x] The protocol version header is checked after the token and the route. A missing or unsupported version gets `FailedPrecondition` with a reason that says the Worker must be recreated.
- [x] `Hello` answers with the Worker's name and Repository. A pending Worker is answered `Hello`.
- [x] A Worker port serves Worker services only. A host method sent to it gets `Unimplemented`.
- [x] `brig-worker hello` reads its address and token from `BRIG_COORDINATOR_URL` and `BRIG_WORKER_TOKEN`. Its first line is `accepted` or `refused: <kind>: <reason>`, and it exits 0, 1, 2 for bad usage or 3 when the Coordinator is not reachable.
- [x] The scenario builder starts in `brig-testkit`: it reaches the scenario "one live Worker" by calling `brig-coordinator`'s own functions in-process on a fresh database, with no SQL fixture file. A CLI test starts a real Coordinator on the home it produced and runs `brig-worker hello` against it.

## Comments

### 2026-12-29: built

- **The Coordinator's functions** are methods of `Coordinator`, which `brig-coordinator` now exports: `register_worker`, `confirm_worker` and `workers`. `with_coordinator` hands a caller one that serves nobody, holding the same lock a running Coordinator holds. The scenario builder uses it. It does not count as a run in `coordinator_runs`.
- **The token** is 64 lower-case hex digits, sent as `authorization: Bearer <token>`. The hash is of those digits. `brig-domain` has no I/O, so the random bits are drawn in `brig-coordinator` and handed to it. A request with two `authorization` headers is refused.
- **The table** is `workers`. The Repository is kept by name, because there is no table of Repositories yet; the ticket that adds one has to move it. A Worker is live when `confirmed_at_ms` is set. The unique name and the unique port are indexes and not part of the table, so that the ticket that removes Workers can replace them with ones that leave removed Workers out.
- **A name's shape** (1 to 48 bytes and so on) is not checked here. `register_worker` refuses only a name that is taken. The check belongs to the checked conversion of `RegisterWorker`, with the rule [12](12-projects-and-record-of-host-side-changes.md) writes for Projects.
- **Standing.** A pending Worker whose port is taken reads as pending, because removing it is the cure either way. "Port taken" is decided once, when the Coordinator starts, and lasts until the next start. Any failure to open a stored port counts, and the log says which. Nothing shows a standing yet: `workers()` returns it.
- **Order at start.** The Worker ports open before the unix socket, so a Coordinator that answers on the socket has them open. The run is recorded after both.
- **The token and version checks** are in `gate.rs`, in front of the generated service. The version is checked only for a path that is a Worker call, so an unknown call from an outdated Worker is `Unimplemented`. `brig-proto` makes the list of Worker calls from the `.proto` files.
- **Stopping.** The Worker ports stop on the same signal and within the same 5 seconds as the unix socket. The accept loop, the limits and the typed detail are left to [07](07-worker-port-limits-typed-refusals-and-shutdown.md).
- **`brig-worker hello`** prints `accepted`, then `Worker:` and `Repository:`, on standard output. A Refusal is printed there too. A missing or unusable address or token exits 2, with the message on standard error. Until 07 brings the typed detail, `brig-worker` works the kind out from the status alone, so `FailedPrecondition` always reads as `version`. It does not retry yet.
- **The CLI tests** are in `crates/brig-worker/tests/cli`. They need the `brig` program too, which Cargo cannot promise to a test of another package: the one beside the test is used, or it is built when there is none. `cargo xtask ci` builds both. After a change to the Coordinator, `cargo nextest run -p brig-worker` alone can use an older `brig`.
- **The scenario** `one_live_worker` sets `worker_ports = "os"`. The port is free between the scenario and the start of the real Coordinator, so another program could in principle take it.
- **New dependencies:** `sha2` and `subtle`, which the spec names, and `getrandom`. `subtle` is under BSD-3-Clause, which `deny.toml` now allows.
