# 04: `brig coordinator run` and `brig status` over the unix socket

**What to build:** The Operator starts the Coordinator in a pane with `brig coordinator run` and asks it how it is with `brig status`. This is the first path through every host-side layer: the host CLI's frame, the unix socket, the host service behind the strict codec, and configuration and paths. It also sets up the CLI integration tests that every later ticket uses.

**Spec:** [Running it](../../v1-spec/spec.md#running-it), [Listeners](../../v1-spec/spec.md#listeners), [Configuration and paths](../../v1-spec/spec.md#configuration-and-paths), [8.1 Grammar and output](../../v1-spec/spec.md#81-grammar-and-output), [8.5 `brig status`](../../v1-spec/spec.md#85-brig-status) and [Tests](../../v1-spec/spec.md#tests).

**Blocked by:** [03](03-brig-proto-strict-codec-and-schema-rules.md).

**Status:** resolved

- [x] `brig coordinator run` runs in the foreground, logs to stderr, and serves the host service on an owner-only unix socket under Brig's data directory.
- [x] It stops on Ctrl-C or SIGTERM.
- [x] It refuses to start when another Coordinator holds the socket. A socket file left behind by a Coordinator that is gone does not stop it.
- [x] `brig status` calls `GetStatus` and prints the version and commit and the protocol version. With `--json` it prints the same as JSON.
- [x] When the Coordinator is not running, `brig status` says so, names `brig coordinator run`, still prints the version, and exits 3.
- [x] The host CLI's frame: `brig <noun> <verb>` with `status` as a bare command; exit codes 0 done, 1 refused by the Coordinator, 2 bad usage, 3 Coordinator not reachable; `--json` on every command that reads; `brig --version` shows the version and the commit.
- [x] `config.toml` is read once at start from Brig's configuration directory, honouring `XDG_CONFIG_HOME`. Every key is optional and the file may be absent. An unknown key refuses the start and names the key.
- [x] The five named keys are read and checked: `attachment_bytes` (64 KiB to 3 MiB, default 1 MiB), `attachments_per_claim` (200), `worker_calls_per_minute` (60), `usage_rows_per_hour` (20,000) and `worker_ports` (`24800-24999` or `os`). A value out of range refuses the start.
- [x] `BRIG_HOME` moves the configuration and the data directory under a single directory.
- [x] The host half runs the strict codec and checks the protocol version header. A version Refusal on the socket says to restart the Coordinator.
- [x] CLI integration tests drive the built `brig` binary. Each gets a temporary Brig home and a real Coordinator process, and compares output with `snapbox`. They run in `cargo xtask ci`.

## Comments

### 2026-12-29: built

- **Where things are.** Under `BRIG_HOME` the configuration is `config.toml` and the data directory is `data/`. In the data directory the socket is `coordinator.sock`, and `coordinator.lock` stands beside it. `XDG_DATA_HOME` is not read, because the spec names only `XDG_CONFIG_HOME`.
- **Who holds the socket** is decided by a lock on `coordinator.lock`, which the operating system lets go when the process ends, however it ends. Whoever has the lock may remove a socket left behind, so two Coordinators starting at once cannot both win.
- **Owner-only** is the socket's mode, 0600, and also the data directory's, 0700, which is set at every start.
- **`brig status`** prints the version and the message about the Coordinator separately: the version on standard output, the message on standard error. In `--json`, `reachable` says whose version it is: the Coordinator's when true, this `brig`'s when false. `protocol_version` is there only when true.
- **Exit 1** is also what a Coordinator that cannot start gives, a refused configuration included.
- **An ordinary call** gives up after 30 seconds and exits 3, as in the spec's time limits. `HoldPane` will need a client without that limit.
- **The order of the checks.** On the socket the protocol version is checked before the route, not after it as in 7.3, because it is an interceptor in front of the whole host service. A `brig` of another protocol version is therefore told to restart the Coordinator even when it makes a call the Coordinator does not know. [07](07-worker-port-limits-typed-refusals-and-shutdown.md) covers the order for the Worker half.
- **Stopping.** The 5 seconds for calls in flight are here already, because a silent connection would otherwise keep Ctrl-C from working. A failed accept, such as when the process has no file descriptors left, is logged and followed by a one-second pause, because tonic would retry it at once and say nothing; the accept loop in 07 has to keep that. The accept loop itself, the HTTP/2 settings and answering held calls are left to 07.
- **The settings** are read, checked and logged at start. Nothing uses them yet. A key the spec lists that is not one of the five is refused as unknown until its ticket adds it.
- **The commit** is the first 12 digits, taken when `brig-coordinator` is built, or `unknown-commit` outside a git repository. It does not say whether the working tree had changes.
- **CLI tests** are in `crates/brig/tests/cli`. `BrigHome` in `brig-testkit` gives a temporary home, `brig([...])` runs the program with a `snapbox` assertion, and `start_coordinator()` returns once the socket answers. `[HOME]`, `[VERSION]` and `[COMMIT]` stand for themselves in expected output. `SNAPSHOTS=overwrite` rewrites the expected output, which is why the lint against needless `r#` is off.
