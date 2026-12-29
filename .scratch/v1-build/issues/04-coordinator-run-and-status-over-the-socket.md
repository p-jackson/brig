# 04: `brig coordinator run` and `brig status` over the unix socket

**What to build:** The Operator starts the Coordinator in a pane with `brig coordinator run` and asks it how it is with `brig status`. This is the first path through every host-side layer: the host CLI's frame, the unix socket, the host service behind the strict codec, and configuration and paths. It also sets up the CLI integration tests that every later ticket uses.

**Spec:** [Running it](../../v1-spec/spec.md#running-it), [Listeners](../../v1-spec/spec.md#listeners), [Configuration and paths](../../v1-spec/spec.md#configuration-and-paths), [8.1 Grammar and output](../../v1-spec/spec.md#81-grammar-and-output), [8.5 `brig status`](../../v1-spec/spec.md#85-brig-status) and [Tests](../../v1-spec/spec.md#tests).

**Blocked by:** [03](03-brig-proto-strict-codec-and-schema-rules.md).

**Status:** ready-for-agent

- [ ] `brig coordinator run` runs in the foreground, logs to stderr, and serves the host service on an owner-only unix socket under Brig's data directory.
- [ ] It stops on Ctrl-C or SIGTERM.
- [ ] It refuses to start when another Coordinator holds the socket. A socket file left behind by a Coordinator that is gone does not stop it.
- [ ] `brig status` calls `GetStatus` and prints the version and commit and the protocol version. With `--json` it prints the same as JSON.
- [ ] When the Coordinator is not running, `brig status` says so, names `brig coordinator run`, still prints the version, and exits 3.
- [ ] The host CLI's frame: `brig <noun> <verb>` with `status` as a bare command; exit codes 0 done, 1 refused by the Coordinator, 2 bad usage, 3 Coordinator not reachable; `--json` on every command that reads; `brig --version` shows the version and the commit.
- [ ] `config.toml` is read once at start from Brig's configuration directory, honouring `XDG_CONFIG_HOME`. Every key is optional and the file may be absent. An unknown key refuses the start and names the key.
- [ ] The five named keys are read and checked: `attachment_bytes` (64 KiB to 3 MiB, default 1 MiB), `attachments_per_claim` (200), `worker_calls_per_minute` (60), `usage_rows_per_hour` (20,000) and `worker_ports` (`24800-24999` or `os`). A value out of range refuses the start.
- [ ] `BRIG_HOME` moves the configuration and the data directory under a single directory.
- [ ] The host half runs the strict codec and checks the protocol version header. A version Refusal on the socket says to restart the Coordinator.
- [ ] CLI integration tests drive the built `brig` binary. Each gets a temporary Brig home and a real Coordinator process, and compares output with `snapbox`. They run in `cargo xtask ci`.
