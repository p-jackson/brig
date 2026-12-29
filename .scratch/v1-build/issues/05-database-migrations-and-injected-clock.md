# 05: The database, forward-only migrations and the injected clock

**What to build:** The Coordinator keeps its record in a SQLite database that it creates and migrates by itself when it starts. Its first record is of when it was running, and `brig status` shows how long it has been up. Time comes from one injected clock, so a test can move a minute or twenty forward without waiting.

**Spec:** [Database](../../v1-spec/spec.md#database), [What the Coordinator holds](../../v1-spec/spec.md#what-the-coordinator-holds), [Toolchain and dependencies](../../v1-spec/spec.md#toolchain-and-dependencies) and [Tests](../../v1-spec/spec.md#tests).

**Blocked by:** [04](04-coordinator-run-and-status-over-the-socket.md).

**Status:** resolved

- [x] sqlx 0.9.1 with SQLite, in `brig-coordinator` only, with compile-time checked queries. Write-ahead logging, foreign keys on, `STRICT` tables.
- [x] Migrations are embedded with `sqlx::migrate!`, applied when the Coordinator starts, and forward-only.
- [x] The database file is copied aside before a migration runs. A start with nothing to migrate copies nothing.
- [x] The `.sqlx` directory is committed and every build runs with `SQLX_OFFLINE=true`. `cargo xtask ci` runs `cargo sqlx prepare --check --workspace`, with `sqlx-cli` pinned to the same version as sqlx.
- [x] The Coordinator reads time from one injected clock and from nowhere else.
- [x] The Coordinator records its start time and a "last alive" time written every minute. A test with the injected clock shows the "last alive" time written without waiting a minute.
- [x] An earlier run's start and "last alive" times stay on the record after a restart. Nothing is deleted.
- [x] `brig status` and its `--json` show how long the Coordinator has been up.
- [x] Recording each wake from sleep is left to the slice that makes a Worker silent.

## Comments

### 2026-12-29: built

- **The database** is `brig.db` in the data directory. It is opened after the lock is taken, so only one Coordinator can migrate it, and before the socket listens, so a Coordinator that answers has its database ready.
- **The copy** is `brig-before-0002.db`, named by the first migration about to be applied. It is made with `VACUUM INTO`, which also takes in what is still in the write-ahead log, under another name first, so a copy that was cut short never looks like a whole one. The copies are not tidied up. A second try at the same migration writes the same copy again. A database made by this very start has nothing to copy.
- **A database from a newer Brig** refuses the start and says so, before anything is copied. Going back is done by hand with the Coordinator stopped: delete `brig.db-wal` and `brig.db-shm` if they are there, then put the copy in place of `brig.db`. A log left beside a restored copy would be replayed onto it. A start that fails closes the database, so it leaves no log behind, but a Coordinator that was killed does.
- **`cargo xtask prepare`** writes `.sqlx` again. It and the check use a database of their own at `target/sqlx/brig.db`, made from the migrations each time. `SQLX_OFFLINE=true` is in `.cargo/config.toml`, so it holds for every build. sqlx only warns about a leftover file in `.sqlx`.
- **The check covers library and program code only.** `cargo sqlx prepare` does not look inside tests, so a test uses `sqlx::query_as` and not `query!`.
- **`Clock`** is either the system's or set through a `tokio` watch channel, which is how a test or the scenario builder moves it. The waits in the host service go through it too. `crates/brig-coordinator/clippy.toml` refuses the usual ways of reading the time anywhere else in the crate. It replaces the root `clippy.toml` for that crate, so it repeats the root's lines. Two times are not from the `Clock`: the log's own, and `installed_on` in sqlx's migrations table.
- **The record** is one row in `coordinator_runs` for each run, in whole milliseconds. The "last alive" time starts as the start time. A clean stop does not write it once more. It never goes back, so a system clock that is set back leaves it standing until the time has caught up. A write that fails is logged and tried again a minute later.
- **`uptime_ms`** is field 4 of `GetStatusResponse` and a key in `--json`. For a person it reads `Up for: 3d 2h 5s`. It is time by the clock on the wall, so it counts sleep, and it reads `0s` while the clock is set to before the start. The field is optional, so a Coordinator from before it is shown without an uptime. The protocol version stays at 1, because the Worker half has not changed.
- **New dependency:** `jiff`, which the spec names, for the time.
