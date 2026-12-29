# 06: A Worker port answers `brig-worker hello`

**What to build:** A registered Worker has its own listening port and its own token, and `brig-worker hello` run with that address and token is answered with the Worker's name. A token alone or a reachable port alone gets nothing. This is the first path through the Worker half: the Worker's record, the port, the token check ahead of routing, the Worker service and the Worker CLI. Workers are registered here by a Coordinator function; `brig worker add` and the host calls around it come later.

**Spec:** [Worker identity](../../v1-spec/spec.md#worker-identity), [Listeners](../../v1-spec/spec.md#listeners), [7.1 Worker half](../../v1-spec/spec.md#71-worker-half), [7.3 Our own code in front of the services](../../v1-spec/spec.md#73-our-own-code-in-front-of-the-services), [9.1 The commands](../../v1-spec/spec.md#91-the-commands) and [ADR 0002](../../../docs/adr/0002-worker-identified-by-token-and-port.md).

**Blocked by:** [05](05-database-migrations-and-injected-clock.md).

**Status:** ready-for-agent

- [ ] Registering a Worker is a function in `brig-coordinator` that returns the token and port and makes the Worker pending. Confirming it makes it live. The Worker's record holds its name, Repository or none, token hash, port, `brig-worker` version and kit hash.
- [ ] The token is 256 random bits from the operating system. Only its SHA-256 hash is stored, and the compare is constant-time. Hash and compare live in `brig-domain`.
- [ ] A new Worker takes the lowest free port in the `worker_ports` range, on `127.0.0.1` with no TLS. `os` asks the operating system. The port is stored and stays the Worker's.
- [ ] The Coordinator opens a listener for each stored Worker when it starts, and for a Worker registered while it runs.
- [ ] A stored port that is taken when the Coordinator starts does not stop it. That Worker's standing is "port taken", with the port number. A Worker's standing is one field from one function: pending, port taken or live.
- [ ] The token check runs ahead of all routing. No token, a wrong token and another Worker's token each get `Unauthenticated`, with the same answer for a path that exists and one that does not.
- [ ] The protocol version header is checked after the token and the route. A missing or unsupported version gets `FailedPrecondition` with a reason that says the Worker must be recreated.
- [ ] `Hello` answers with the Worker's name and Repository. A pending Worker is answered `Hello`.
- [ ] A Worker port serves Worker services only. A host method sent to it gets `Unimplemented`.
- [ ] `brig-worker hello` reads its address and token from `BRIG_COORDINATOR_URL` and `BRIG_WORKER_TOKEN`. Its first line is `accepted` or `refused: <kind>: <reason>`, and it exits 0, 1, 2 for bad usage or 3 when the Coordinator is not reachable.
- [ ] The scenario builder starts in `brig-testkit`: it reaches the scenario "one live Worker" by calling `brig-coordinator`'s own functions in-process on a fresh database, with no SQL fixture file. A CLI test starts a real Coordinator on the home it produced and runs `brig-worker hello` against it.
