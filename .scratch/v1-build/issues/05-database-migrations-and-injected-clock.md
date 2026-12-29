# 05: The database, forward-only migrations and the injected clock

**What to build:** The Coordinator keeps its record in a SQLite database that it creates and migrates by itself when it starts. Its first record is of when it was running, and `brig status` shows how long it has been up. Time comes from one injected clock, so a test can move a minute or twenty forward without waiting.

**Spec:** [Database](../../v1-spec/spec.md#database), [What the Coordinator holds](../../v1-spec/spec.md#what-the-coordinator-holds), [Toolchain and dependencies](../../v1-spec/spec.md#toolchain-and-dependencies) and [Tests](../../v1-spec/spec.md#tests).

**Blocked by:** [04](04-coordinator-run-and-status-over-the-socket.md).

**Status:** ready-for-agent

- [ ] sqlx 0.9.1 with SQLite, in `brig-coordinator` only, with compile-time checked queries. Write-ahead logging, foreign keys on, `STRICT` tables.
- [ ] Migrations are embedded with `sqlx::migrate!`, applied when the Coordinator starts, and forward-only.
- [ ] The database file is copied aside before a migration runs. A start with nothing to migrate copies nothing.
- [ ] The `.sqlx` directory is committed and every build runs with `SQLX_OFFLINE=true`. `cargo xtask ci` runs `cargo sqlx prepare --check --workspace`, with `sqlx-cli` pinned to the same version as sqlx.
- [ ] The Coordinator reads time from one injected clock and from nowhere else.
- [ ] The Coordinator records its start time and a "last alive" time written every minute. A test with the injected clock shows the "last alive" time written without waiting a minute.
- [ ] An earlier run's start and "last alive" times stay on the record after a restart. Nothing is deleted.
- [ ] `brig status` and its `--json` show how long the Coordinator has been up.
- [ ] Recording each wake from sleep is left to the slice that makes a Worker silent.
