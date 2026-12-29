# Engineering baseline

Type: grilling
Status: resolved
Blocked by: 04, 08, 17, 21

## Question

What does the project skeleton look like, within the fixed tech constraints in the map Notes?

- How the workspace is split into crates.
- What "strict linting" means concretely.
- How CLI integration tests with fixtures are set up, and how the Playwright suite runs against the Coordinator.
- Which targets are fuzzed and with what.
- What runs in CI.
- Which protocol carries the Coordinator's interface, and how it sits beside the topcoat pages. The Operator wants gRPC or something equally typed, not hand-written JSON, with the choice resting on crate quality. [Typed wire protocol](17-typed-wire-protocol.md) has the candidates and a recommendation; [Wire protocol trial](21-wire-protocol-trial.md) checks it against sbx.
- Which crates render and sanitise Worker-written markdown for the board.
- Which topcoat version to start on and how tightly to pin it, given breaking changes in most releases and a 0.13 redesign pending.
- How the Coordinator is distributed, given topcoat needs an asset bundle directory next to the binary and its own CLI to build it.

Facts from [Trust boundary and Worker auth](08-trust-boundary-and-worker-auth.md) that bear on this:

- The Coordinator has three kinds of listener: one port per Worker on `127.0.0.1` (opened and closed as Workers are added and removed), a unix socket for the host CLI, and the board's port.
- The protocol must be defined by a schema, typed at both ends, refuse malformed input, enforce size caps before decoding, and have decoders that can be fuzzed directly. Protobuf tolerates unknown fields, so a protobuf design needs a checked conversion into domain types.
- Fuzz targets are fixed: every decoder for a Worker request, the token check, and a stateful test that no sequence of Worker calls changes anything outside the caller's claimed Task. The tools are this ticket's to choose.
- Limits on what a Worker supplies (Attachment size and count, body size, request rate) have defaults that can be changed in configuration, so the Coordinator needs a configuration file.
- The board renders Worker markdown on the server with raw HTML escaped, links as plain text and images over `https` only, behind a content security policy.

Facts from [Worker provisioning](10-worker-provisioning.md) that bear on this:

- There are two programs: `brig` on the host and `brig-worker` in the Sandbox, built from one workspace and sharing the protocol types. The Sandbox is always Linux.
- Brig's two kits (`brig-worker` with its two skills, and `gh stack`) are built into the `brig` binary and written to `~/.local/share/brig/kits/<version>/` when first needed. So the `brig` build has to embed the `brig-worker` binary and the skill files; how is this ticket's to decide.
- The protocol carries a version, and the Coordinator refuses a Worker whose version it does not support.
- Brig records the sbx version it was tested against, and `brig worker add` warns when the installed one differs.
- The host CLI creates and removes Sandboxes by running `git` and `sbx` as child processes. The Coordinator never creates or removes one; the only git it runs is the fetching [Getting work out](09-getting-work-out.md) gave it. CLI integration tests therefore need a stand-in for `sbx`.
- Brig stores no credential values: a Repository records a command that prints its GitHub token, and Linear keys and Claude's sign-in are the Operator's own sbx secrets. The only secret-derived thing in the database is the hash of each Worker token.

Facts from [Getting work out](09-getting-work-out.md) that bear on this:

- The Coordinator runs git as a subprocess against each Repository's registered checkout: a fetch from a Sandbox (which calls the `sbx` binary), listing the paths a Change touched, creating and removing refs and worktrees. It makes no call to GitHub.
- It matches changed paths against path patterns, Brig's defaults plus any a Repository added. The matcher is a small deterministic function that decides whether a pull request may open unattended, so it is a candidate for property tests or fuzzing.
- Commit ids and pull request URLs reported by a Worker are checked for shape and compared with what the Verdict named. Both come from an untrusted Worker and end up as arguments to git, so they join the inputs that are validated before use.

Facts from [Board](11-board.md) that bear on this:

- The board is a web page only. It shows a banner, turns grey and disables its buttons when the connection to the Coordinator is lost, which needs a small script of Brig's own, under a content security policy that allows no inline scripts.
- Two settings join the configuration file: how long before a Worker counts as silent (15 minutes by default) and an optional Linear workspace name.
- The Playwright suite covers approve, send back, reject, release, adding a Task from a Follow-up, and the lost connection.

Facts from [Wire protocol trial](21-wire-protocol-trial.md) that bear on this:

- Transport no longer sorts the protocol candidates. Connect over HTTP/1.1, gRPC proper over cleartext HTTP/2 and plain HTTP all cross from a Sandbox to the host. The choice now rests on connectrpc and buffa's hardening controls and keeping HTTP/2 off Worker ports, against tonic and prost's maturity.
- The Worker CLI has two routes to the Coordinator and must pick one on purpose: a client that reads `HTTP_PROXY` goes through sbx's proxy, and one with no proxy support goes direct. The proxy rewrites `Host`, adds headers and buffers streamed responses; the direct route does none of that.
- A request can be held for 10 minutes on either route, so the long poll is not limited by sbx. A held request does not keep a Sandbox running.
- A connectrpc 0.10.0 and buffa 0.9.2 prototype worked across the boundary. Code generation ran from `build.rs` with the `protox` crate, with no `protoc` or `buf`. `brig-worker` built as a static musl binary with the stock toolchain.
- With those crates, four things are our own code in front of the service: serving HTTP/1.1 only, a content-type allowlist (gRPC and gRPC-Web framing cannot be switched off), the token check (the crate's own hook runs too late for some requests), and refusing unknown fields (the tidy way uses functions hidden from the crate's documentation).
- Building the whole workspace at once let the client crate's features turn HTTP/2 back on in the server. The workspace needs a check that the Coordinator's build has the features it means to have.
- Not tried in the prototype: a Topcoat page in the same process, and a fuzz target.

## Answer

Settled with the Operator over two rounds and one set of follow-ups; the rounds are in the comments below. No term was added to `GLOSSARY.md`. ADR: [the Coordinator's interface is gRPC, carried by tonic and prost](../../../docs/adr/0010-coordinator-interface-is-grpc-on-tonic.md). One claim is still to be checked in a Sandbox: [gRPC trial](28-grpc-trial.md).

### The protocol

- **Contract.** `.proto` files with two services, one for Workers and one for the host side, compiled from `build.rs` by `protox`, so neither `protoc` nor `buf` is needed. Unary calls only. The wait for the Operator is a long poll.
- **Crates.** tonic 0.14 with prost 0.14, with no TLS, no compression and without tonic's optional axum router.
- **Listeners.** A Worker port is built from the Worker service alone, the unix socket from the host service alone, and the board's port is Topcoat's. All run in one process and stop on one signal. Nothing is mounted inside anything else.
- **Our own code in front of the service**, each piece shown working in the tonic probe:
  - A token check ahead of all routing.
  - A strict codec that re-encodes every decoded request and refuses it when the bytes differ, which refuses unknown fields for every method.
  - Explicit HTTP/2 limits: a cap on resets after protocol errors, a limit on concurrent streams, smaller flow-control windows, and keepalive so a frozen caller is dropped.
  - A check of content type and HTTP method.
  - A connection cap in our own accept loop.
  - A separate instance of the service for the Attachment upload, with its own size cap.
  - A deadline on shutdown.
- **Rules the strict codec puts on the schema.** A `map` field is generated as an ordered map. A `oneof` never has field numbers that straddle another field.
- **Every message still passes a checked conversion into domain types**, as [Trust boundary and Worker auth](08-trust-boundary-and-worker-auth.md) required. That is where missing fields and the caps on Worker text are caught.
- **Fallback.** connectrpc with buffa from the same `.proto` files, if [gRPC trial](28-grpc-trial.md) fails.

### The workspace

Each crate depends only on the ones above it.

| Crate | Kind | Holds |
|---|---|---|
| `brig-proto` | library | The `.proto` files, the generated types, the strict codec, the protocol version |
| `brig-domain` | library | Everything pure that decides: domain types, the checked conversion from wire messages, Stage order, validators, the path matcher, the token hash and compare, the markdown renderer. No I/O |
| `brig-coordinator` | library | The sqlx store, both gRPC services, the listeners, the git subprocess, configuration |
| `brig-board` | library | The Topcoat pages, kept apart so Topcoat's churn and slow macro builds stay in one place |
| `brig` | program | The host CLI, starting the Coordinator and the board, the `sbx` and `git` child processes, the embedded kits and `brig-worker` |
| `brig-worker` | program | Depends on `brig-proto` only |
| `brig-testkit` | test only | The scenario builder and the `sbx` stand-in |
| `xtask` | program | `ci`, `build`, `install`, the comment check |

- Beside the workspace: `fuzz/` (the cargo-fuzz crate, with its own lock file) and `board-tests/` (Playwright).
- `brig` must reference `brig-board` once (`use brig_board as _;`), or Topcoat finds no pages.
- CI checks that `brig-worker`'s dependency tree holds no other crate of ours, nor sqlx or Topcoat. This replaces the feature check the connectrpc prototype called for.

### Linting and comments

- **Lints.** One `[workspace.lints]` table inherited by every crate. Warnings are denied in CI and by the check command, not on every local build.
  - `unsafe_code = "forbid"`.
  - clippy `all` and `pedantic`, with a short allow list in the workspace manifest.
  - Outside tests, `unwrap_used`, `expect_used`, `panic`, `indexing_slicing`, `todo`, `unimplemented` and `dbg_macro` are denied, because a panic in the Coordinator is an outage a Worker can cause.
  - A suppression is `#[expect(…, reason = "…")]` only, enforced by `allow_attributes` and `allow_attributes_without_reason`.
- **Formatting and supply chain.** `cargo fmt --check` with default rustfmt; `cargo-deny` (advisories, a licence allow list, crates.io as the only source, bans); Cargo's own `unused_dependencies` lint; `typos`.
- **Not used.** `missing_docs`, `arithmetic_side_effects`, `taplo`.
- **No comments.** The Operator finds agent-written comments seldom useful. All hand-written Rust and TypeScript in the Brig repository carries none, tests and build scripts included.
  - Exception: `///` documentation on an item a library crate exports, and one `//!` paragraph at a library crate's root. It is allowed and never required. The programs and test crates export nothing and carry none.
  - Exception: documentation on services, methods, messages and fields in the `.proto` files.
  - TypeScript's `@ts-expect-error` with its description is a tool directive and is allowed. `@ts-ignore` and `eslint-disable` are banned.
  - A check in `cargo xtask ci` fails on any other comment and on documentation attached to a non-exported item. A small ESLint rule does the same for TypeScript.
  - SQL, TOML and shell follow the rule by convention.
  - The rule is stated in the Brig repository's own `CLAUDE.md`. It is a rule for the Brig project only: the skills Brig ships to Workers say nothing about comments in the Repositories they work in.

### Toolchain and dependencies

- `rust-toolchain.toml` names one exact stable release (1.101.0 is current), edition 2024.
- `Cargo.lock` is committed and every command runs with `--locked`.
- Pre-1.0 crates with frequent breaking releases, Topcoat above all, get exact `=` pins and are upgraded one at a time on purpose. The rest use caret requirements.
- **Ordinary crates** follow blessed.rs where it has an entry: `tokio`, `clap` (derive), `tracing` with `tracing-subscriber`, `serde`, `toml`, `jiff`, `tempfile`; `thiserror` in libraries and `anyhow` at the edge of the two programs.
- **Worker tokens.** 256 random bits from the operating system, stored as a SHA-256 hash (`sha2`) and compared in constant time (`subtle`). No password hash, because the token cannot be guessed.

### Configuration and paths

- `~/.config/brig/config.toml`, honouring `XDG_CONFIG_HOME`, read with `serde` and `toml`. Unknown keys are refused, every key is optional, the file may be absent, and it is read once at start.
- `~/.local/share/brig/` holds the database, the unpacked kits and assets, and the host CLI's unix socket (owner-only).
- The paths are the same on Linux and macOS.
- One environment variable, `BRIG_HOME`, moves all of it under a single directory for tests.

### Database

- sqlx 0.9.1 with SQLite, in `brig-coordinator` only.
- The `.sqlx` directory is committed and every build runs with `SQLX_OFFLINE=true`. CI runs `cargo sqlx prepare --check --workspace`, and `sqlx-cli` is pinned to the same version.
- Migrations are embedded with `sqlx::migrate!`, applied when the Coordinator starts, and forward-only. The database file is copied aside before one runs.
- Write-ahead logging, foreign keys on, `STRICT` tables.
- The Coordinator reads time from one injected clock.

### The board

- **Topcoat 0.12.1, pinned exactly.** `xtask` installs `topcoat-cli` at the same version into the repository's own tools directory. 0.13 is taken as a change of its own once it is released.
- **Rules**, each from the Topcoat probe:
  - Live regions only. No streamed responses, runtime expressions or inline event handlers, since those need inline scripts or eval.
  - The live endpoint has a fixed path, so a tab left open survives an upgrade.
  - The content security policy is `default-src 'none'; script-src 'self'; style-src 'self'; img-src 'self' https:; connect-src 'self'; form-action 'self'; base-uri 'none'; frame-ancestors 'none'`, attached by the layer that also covers the router's own error pages.
  - The lost-connection script is a classic script placed before the runtime that wraps `WebSocket`, since the runtime exposes nothing to observe.
- **Markdown.** `pulldown-cmark` 0.13.6 with an event filter of our own: raw HTML becomes escaped text, a link becomes its text followed by its address as plain text, and an image is kept only when its address is `https`. Tables, strikethrough and task lists are on, wikilinks are off, and there is no syntax highlighting. No sanitiser runs in production.

### Tests

- **CLI integration tests** drive the built binaries. Each test gets a temporary Brig home, a real Coordinator process and real `git` on fixture repositories. Output is compared with `snapbox`.
- **The `sbx` stand-in** is a Rust program in `brig-testkit`, never shipped and put first on `PATH`. It records every call and answers from a per-test script.
- **Smoke tests** that really call `sbx` exist in a limited number. They are opt-in and not part of CI.
- **The scenario builder** is a Rust library in `brig-testkit`. It reaches a named scenario by calling `brig-coordinator`'s own functions in-process, the same ones the gRPC handlers call, on a fresh database, and builds the fixture repositories a scenario needs. There are no SQL fixture files. With the injected clock a scenario can make a Worker silent for 20 minutes without waiting.
- **Playwright** lives in `board-tests/`: npm, Chromium only, TypeScript with `strict`, `noUncheckedIndexedAccess` and `exactOptionalPropertyTypes`, linted with typescript-eslint's strict type-checked rules. Each test file runs the scenario program, then starts a real Coordinator on the home it produced and a free port. The action a test is about always goes through the real Coordinator. Every test fails on any content security policy violation. The lost-connection test kills the Coordinator.
- **Page tests** run in-process with a stub asset catalog, so they need no bundle.

### Fuzzing

- **`cargo-fuzz`** (libFuzzer with `arbitrary`), on a nightly toolchain pinned by date and used only for this: every decoder for a Worker request with its checked conversion, and the token check.
- **`proptest` with `proptest-state-machine`**, on stable in every test run: the stateful test that no sequence of Worker calls changes anything outside the caller's claimed Task, and the path matcher.
- **Two targets join** the three that [Trust boundary and Worker auth](08-trust-boundary-and-worker-auth.md) fixed: the markdown renderer (its output never holds a tag or attribute outside the allow list, checked with `ammonia`), and the validators for the commit ids and pull request URLs a Worker reports.
- Corpora are committed.

### CI

- **One command.** `cargo xtask ci` runs everything, on the Operator's machine and inside a Sandbox, so Brig's own Workers can run it as their checks.
- **Hosting.** A private GitHub repository. An Actions workflow calls the same command on Linux x86_64 for every push.
- **What it runs.** Format and lints, the comment check, `cargo-deny`, the sqlx offline-data check, the `brig-worker` and asset builds, unit and CLI tests under `cargo-nextest`, Playwright, 60 seconds of each fuzz target, and the `brig-worker` dependency check.
- **A scheduled job** fuzzes for longer and re-checks advisories.
- **No coverage gate** in v1.

### Platforms

- **Supported hosts:** Linux x86_64 and macOS on aarch64. CI runs on Linux x86_64 only.
- **`brig-worker`** is a static musl binary for the host's architecture: `x86_64-unknown-linux-musl` or `aarch64-unknown-linux-musl`. Each `brig` build embeds one.
- **Code rule.** Nothing Linux-only is used without a macOS path beside it.
- **How macOS is checked.** The GitHub workflow has a macOS job that runs only when started by hand (build, unit tests, CLI tests). Before a release it and the smoke tests are run on a Mac. A failure on macOS is a bug, not a known limit.
- **Unverified.** That a Sandbox on Apple Silicon is aarch64 Linux, and that `brig-worker` builds on a Mac with `rust-lld`, the linker that ships with Rust. The Operator finds out at the first build there. If the build fails, the fix (`cargo-zigbuild`) is confined to `xtask`.

### Building and distributing

- **One file.** `cargo xtask build` produces a single `brig` that embeds `brig-worker`, the kits and the asset bundle. A bundle from a different build makes a page panic, and one file cannot be mismatched.
- **Three steps**, because Cargo cannot yet make one binary a dependency of another on stable:
  1. Build `brig-worker` for the host's architecture as a Linux musl binary.
  2. Build `brig` and bundle its assets.
  3. Rebuild `brig` with both embedded by `build.rs`. This is a second link, in release builds only.
- The first two steps are never skipped, because editing an asset file triggers no cargo rebuild.
- **Unpacking.** At start `brig` writes the kits and assets under `~/.local/share/brig/`, in a directory named by a hash of their content. This amends [Worker provisioning](10-worker-provisioning.md), which named the directory by version: a rebuilt development `brig` with the same version would reuse a stale kit.
- **Plain `cargo build`, `cargo check` and the editor still work.** A build with nothing embedded loads assets from beside the binary, and `brig worker add` refuses with a message naming the right command.
- **Distribution.** From source only in v1: `cargo xtask install` builds the release binary and copies it to `~/.local/bin/brig`. Versions are git tags, and `brig --version` shows the version and the commit. No published binaries, no package, no crates.io.
- **sbx.** The version Brig was tested against is a constant in the source.

### Considered and dropped

- **connectrpc with buffa.** See the ADR. It stays the fallback.
- **`bolero`** as one harness for tests and fuzzing: a smaller user base than `cargo-fuzz` and `proptest`.
- **`comrak`**: it escapes raw HTML by itself, but still needs a pass of our own for links and images, and it is not in OSS-Fuzz.
- **`ammonia` in production**: six advisories in two years, cleaning output we generate from a closed set of tags.
- **Fixture SQL files**: first accepted for speed, then replaced by the scenario builder, which is as fast and cannot drift from the schema.
- **A directory of binary plus assets**: simpler to build, but a mismatched pair panics at render.
- **A check on this machine of the cross-architecture musl build**: it would have covered half the Mac claim and needed another Rust target installed.

### Passed to other tickets

- **[gRPC trial](28-grpc-trial.md)** (new): a gRPC call across the Sandbox boundary.
- **The Coordinator's interface** (map, not yet specified): the contract is two gRPC services of unary calls; the schema rules for `map` and `oneof`; how long the long poll holds and what shutdown does to it; the Attachment upload as its own service for its size cap; the status codes a refusal uses (tonic's own are `OutOfRange` for an oversized message and `Cancelled` for an expired deadline); how Worker ports are chosen, given that two Coordinators run side by side in tests; and the function layer beneath the gRPC handlers, which the scenario builder and the board also call.
- **The host CLI and the Lead's skills** (map, not yet specified): how the Coordinator is started and kept running; `brig worker add` refusing in a build with no embedded `brig-worker`; `brig --version` showing the commit.
- **Writing the spec**: the first implementation step is the skeleton this ticket describes, including `CLAUDE.md` stating the no-comments rule.
- **[Worker provisioning](10-worker-provisioning.md)**: the kit directory is named by content hash.
- **[Board](11-board.md)**: the four board rules above.

## Comments

### 2026-12-28: round 1, settled with the Operator

Facts behind the questions were looked up first (blessed.rs, crates.io, the crates' repositories, Cargo's documentation, RustSec; all read on 2026-12-28). The ones that changed what this ticket assumed:

- Cargo's artifact dependencies and per-package targets are still nightly-only, so `brig` cannot name `brig-worker` as a dependency to embed.
- Topcoat is still 0.12.1 and 0.13.0 is unreleased. It sets no content security policy. Its browser runtime compiles expressions with `new Function`, streamed responses emit inline `<script>` with no nonce support, and embedding assets in the binary is unsupported (issue 638). `AssetBundle::load_dir(path)` loads a bundle from any directory. Its default `serve` feature brings the `h2` crate in.
- connectrpc 0.10.0 still has no public way to refuse unknown fields, switch off gRPC framing or serve HTTP/1.1 only, and is pinned to buffa 0.9.2 while buffa 0.10.0 carries hardening fixes for untrusted input. tonic is now `grpc/grpc-rust`, at 0.14.11 (2026-12-16), with no breaking release shipped.
- blessed.rs has no entry for markdown, HTML sanitising, CLI tests, property tests or fuzzing. It lists `tonic` as the only gRPC crate, and `insta` and `cargo-nextest` under testing.

Answers:

- **Linting.** One `[workspace.lints]` table inherited by every crate; warnings are denied in CI and by the check command. `unsafe_code = "forbid"`. clippy `all` and `pedantic` with a short allow list in the workspace manifest. Outside tests `unwrap_used`, `expect_used`, `panic`, `indexing_slicing`, `todo`, `unimplemented` and `dbg_macro` are denied. A suppression is `#[expect(…, reason = "…")]` only (`allow_attributes`, `allow_attributes_without_reason`). `cargo fmt --check` with default rustfmt. `cargo-deny` (advisories, licence allow list, crates.io as the only source, bans), Cargo's `unused_dependencies` lint, `typos`. Not used: `missing_docs`, `arithmetic_side_effects`, `taplo`.
- **Comments (the Operator's rule).** No comments in the code, except documentation on a crate's public items. A lint suppression carries its reason in the attribute and needs no comment. The details are a round 2 question.
- **Toolchain and pinning.** `rust-toolchain.toml` names one exact stable release, edition 2024. `Cargo.lock` is committed and every command runs with `--locked`. Pre-1.0 crates with frequent breaking releases get exact `=` pins and are upgraded one at a time; the rest use caret requirements.
- **CLI integration tests.** The tests drive the built binaries, each with a temporary Brig home, a real Coordinator process and real `git` on fixture repositories. `sbx` is a stand-in: a Rust program in the workspace, never shipped, first on `PATH`, that records every call and answers from a per-test script. Output is compared with `snapbox`. A limited number of smoke tests really call `sbx`; they are opt-in and not part of CI.
- **Playwright.** A `board-tests/` Node project with npm, Chromium only, TypeScript with `strict`, `noUncheckedIndexedAccess` and `exactOptionalPropertyTypes`, linted with typescript-eslint's strict type-checked rules. Each test file starts a real Coordinator on a temporary home and a free port. State is seeded by a test-only Rust program that drives the real interfaces to named scenarios, shared with the CLI tests. Fixture SQL is also acceptable, especially to make scenarios faster. The lost-connection test kills the Coordinator.
- **Fuzzing.** `cargo-fuzz` (libFuzzer with `arbitrary`, on a nightly pinned by date and used only for this) for the decoders with their checked conversion and for the token check. `proptest` with `proptest-state-machine` for the stateful test and the path matcher, run on stable in every test run. Two targets join the fixed three: the markdown renderer (nothing outside the allow list comes out) and the validators for Worker-reported commit ids and pull request URLs. Corpora are committed.
- **CI.** `cargo xtask ci` runs everything, on the Operator's machine and inside a Sandbox. The repository is private on GitHub, and an Actions workflow calls the same command on Linux x86_64 for every push: format, lints, `cargo-deny`, the sqlx offline-data check, the `brig-worker` and asset builds, unit and CLI tests under `cargo-nextest`, Playwright, 60 seconds of each fuzz target, and a check that `brig-worker`'s dependency tree holds no host-side crate. A scheduled job fuzzes for longer and re-checks advisories. No coverage gate.
- **Configuration and paths.** `~/.config/brig/config.toml` (honouring `XDG_CONFIG_HOME`), read with `serde` and `toml`, unknown keys refused, every key optional, the file optional, read once at start. `~/.local/share/brig/` holds the database, the kits and the host CLI's unix socket (owner-only). `BRIG_HOME` moves all of it under one directory for tests.
- **Ordinary crates.** `tokio`, `clap` (derive), `tracing` with `tracing-subscriber`, `serde`, `jiff`, `tempfile`; `thiserror` in libraries and `anyhow` at the edge of the two programs. A Worker token is 256 random bits from the operating system, stored as a SHA-256 hash (`sha2`) and compared in constant time (`subtle`).
- **sqlx.** 0.9.1, in the Coordinator's crate only. `.sqlx` is committed, builds run with `SQLX_OFFLINE=true`, CI runs `cargo sqlx prepare --check --workspace`, and `sqlx-cli` is pinned to the same version. Migrations are embedded with `sqlx::migrate!`, applied at start, forward-only, and the database file is copied aside before one runs. SQLite uses write-ahead logging, foreign keys and `STRICT` tables.
- **Markdown.** `pulldown-cmark` 0.13.6 with an event filter of our own: raw HTML becomes escaped text, a link becomes its text followed by its address as plain text, an image is kept only when its address is `https`. Tables, strikethrough and task lists on; wikilinks off; no syntax highlighting. No sanitiser in production; `ammonia` is used only in the fuzz target as the check.
- **Platforms.** Linux x86_64 and macOS on aarch64 are both supported hosts. CI runs on Linux x86_64 only. `brig-worker` is a static musl binary for the host's architecture. What "supported without CI" requires is a round 2 question.

### 2026-12-28: round 1 follow-ups, settled with the Operator

- **The no-comments rule.** It covers all hand-written Rust and TypeScript in the Brig repository, tests and build scripts included. Two exceptions: `///` documentation on an item a library crate exports, plus one `//!` paragraph at a library crate's root (allowed, never required, so `missing_docs` stays off); and documentation on services, methods, messages and fields in the `.proto` files. `brig`, `brig-worker`, `xtask` and the test programs export nothing and carry none. TypeScript's `@ts-expect-error` with its description is a tool directive and is allowed; `@ts-ignore` and `eslint-disable` are banned. A check in `cargo xtask ci` fails on any other comment and on documentation attached to a non-exported item, and a small ESLint rule does the same for TypeScript. SQL, TOML and shell follow the rule by convention. The rule is stated in the Brig repository's own `CLAUDE.md`. **It is a rule for the Brig project only**: the skills Brig ships to Workers say nothing about comments in the Repositories they work in.
- **Fixtures.** The Operator prefers a scenario builder that the Playwright suite uses over hand-written SQL files that can drift. Its exact form is a round 2 question.
- **macOS.** Same paths on both systems (`~/.config/brig`, `~/.local/share/brig`). Nothing Linux-only is used without a macOS path beside it. A macOS job in the GitHub workflow runs only when started by hand (build, unit tests, CLI tests); before a release it and the sbx smoke tests are run on a Mac; a failure on macOS is a bug. That a Sandbox on Apple Silicon is aarch64 Linux stays assumed and unchecked. The Operator builds from source on the Mac when needed. How `brig-worker` gets built there is a round 2 question.

### 2026-12-28: two loopback probes

Both ran on this machine on loopback only, with no Sandbox, no global install and nothing left running. Everything below was observed unless marked.

**Topcoat 0.12.1** ([../prototypes/topcoat-probe/](../prototypes/topcoat-probe/), findings in its README)

- **A strict content security policy works.** A page with a live region, a form button and a script of our own ran under `default-src 'none'; script-src 'self'; style-src 'self'; img-src 'self' https:; connect-src 'self'; form-action 'self'; base-uri 'none'; frame-ancestors 'none'` with no violation in headless Chromium. A live update showed 35 to 53 ms after the change. `new Function` was never reached, and no response held an inline script. `connect-src 'self'` covers the WebSocket.
- **Inline scripts appear only on streamed responses** (a region that emits during the HTTP response). Those would need hash sources that change with every build, so the board must not use them.
- **Where the policy header is attached matters.** A tower layer misses the router's own 404, 405 and 400 responses. A path-less Topcoat layer that renders errors itself covers them. Neither covers a handler panic, which becomes a 500 outside every layer (read in the source).
- **Lost connection.** The runtime exposes nothing a script can observe, and reconnects at 1, 3, 7 and 15 seconds. A classic script placed before the runtime that wraps `window.WebSocket` saw connect, loss and reconnect, under the strict policy.
- **A tab left open across an upgrade can go stale for good**, because a shard's generated address changes whenever lines above it move. A shard with a fixed path (`#[shard("/board/tasks")]`) recovered within a second.
- **Pages can live in a library crate.** The binary must reference the crate once (`use board as _;`); listing it in `Cargo.toml` alone finds nothing. Release builds with link-time optimisation and stripping behave the same. `topcoat asset bundle` needs `--bin` when the package has more than one binary.
- **The bundle is not tied to a build.** `AssetBundle::load_dir` loads it from any directory, the manifest holds no path or build id, and it is byte-identical across rebuilds and unrelated code changes.
- **A single binary works with a two-pass build**: bundle, then rebuild with the bundle embedded by `build.rs` and written out at start. About 45 lines of our own and a second link. Editing an asset file triggers no cargo rebuild, so the first pass can never be skipped.
- **One process, several listeners.** The Topcoat router on a listener we bound, plus plain hyper on a second port and on a unix socket, ran in one runtime and stopped together on one signal in 4 ms, also with a browser tab connected.
- **Page tests need no bundle.** `Router::handle` works with a stub asset catalog built from the test binary and the runtime layer.
- **Build.** Clean debug build 20 s, release 50 s, 1.5 s after editing one view in debug. 188 packages in the lock file. `h2` is in the graph whenever the server or the runtime is enabled, and no feature turns HTTP/2 off, though serving HTTP/1.1 only is possible with our own accept loop.

**tonic 0.14.11 with prost 0.14.6** ([../prototypes/tonic-probe/](../prototypes/tonic-probe/), findings and transcripts inside), on the same checks as the connectrpc prototype in [Wire protocol trial](21-wire-protocol-trial.md) and the same two `.proto` files unchanged

- **Code generation** from `build.rs` with `protox` took 12 lines and no `protoc`.
- **Calls.** A typed unary call with a bearer token over cleartext HTTP/2, a 1 MiB attachment, and holds of 5 and 120 seconds all worked on TCP and on a unix socket with every setting at its default. The client reads no proxy variable. tonic takes a `unix:` address itself, so no transport of our own is needed.
- **Token check before the body.** With a tower layer in front, a 20 MB upload with no token or a wrong one was refused as `Unauthenticated` 42 times of 42, and the service read none of the body. A per-service interceptor gave the same result, but behind tonic's router it answers `Unimplemented` for an unknown path without a token, which tells the caller which paths exist. A layer in front of everything does not.
- **Size cap before decoding.** Messages of 1.2, 3 and 20 MB against a 1.1 MiB cap were refused 43 times of 43 after one 16 KiB frame. The cap is per service; a per-method cap took two instances of the service and a 40-line path split. What bounds the bytes taken off the socket is the HTTP/2 window (1 MiB by default, 64 KiB when lowered).
- **A refusal never surfaced as a transport error** in 130 refused uploads, where the connectrpc prototype sometimes did.
- **Unknown fields.** prost drops them silently and has no option to refuse. A codec of our own (38 lines, public API only) re-encodes each decoded request and refuses when the bytes differ. It caught unknown fields at top level, nested and in repeated nested messages, for every method at once. It also refuses prost's own encoding of a `map` field unless the map is generated as a `BTreeMap`, and a `oneof` whose field numbers straddle another field when written by another implementation.
- **Wrong service on a listener.** A host method on the Worker port is `Unimplemented`; the Worker listener is built from the Worker service alone.
- **HTTP/1.1** is refused by default.
- **Defaults are weak for an untrusted caller.** No cap on resets after protocol errors (tonic switches off the 1024 that hyper would apply; 3000 malformed requests drew no disconnect), no limit on concurrent streams, no check of content type or HTTP method, no connection cap, and a connection that never sends a byte is never dropped. Each has a setting or needs a few dozen lines of our own; a connection cap in our own accept loop took about 75.
- **Shutdown** drains calls in flight with no deadline, so a held call delays exit until it ends.
- **Fuzz entry points exist** for the message decode and for tonic's framing plus decode. No fuzzer was run.
- **Weight.** 114 packages without axum, a 25-second clean release build, a 2.6 MB server and a 2.4 MB static musl client built with the stock toolchain. tonic works without axum.
- **Not done:** anything across the Sandbox boundary, a 10-minute hold, a fuzzer run.

### 2026-12-28: from Telling the Operator

From [Telling the Operator](25-telling-the-operator.md). One setting joins the configuration file: the Alert command, a list of arguments with `{title}` and `{body}` placeholders, defaulting to `notify-send` on Linux and `osascript` on macOS, where empty turns Alerts off. The Coordinator runs it without a shell when it records one of four events, so it has to be started inside the Operator's desktop session. Building an Alert's text (fixed words, host-written text only, a length cut, control characters removed) is pure deciding code for `brig-domain` and a candidate for a property test. Tests need a stand-in Alert command beside the stand-in `sbx`, and the injected clock has to be able to show a restart and a wake, since each gives every Worker a fresh 15 minutes before it counts as silent.

### 2026-12-28: from Usage accounting

From [Usage accounting](29-usage-accounting.md) ([ADR](../../../docs/adr/0011-usage-arrives-as-claude-codes-export-on-the-worker-port.md)). A Worker port is no longer built from the Worker service alone: OpenTelemetry's logs service is mounted beside it as a third service, after the Worker service and the Attachment upload, with a size cap of its own. The strict codec does not apply to it. It has a lenient decoder that takes a fixed list of fields from request events and a checked conversion into a row, and that pair is one more fuzz target. `brig-proto` gains the OpenTelemetry message types, copied in as `.proto` files or taken from the published crate. One table of rows is added, never pruned in v1, and two settings join the configuration file: the size cap for an export and the cap on rows for each Worker in an hour (20,000). The test scenario builder needs a way to add Usage rows, and the stand-in for a Worker needs to send an export. [Usage export trial](30-usage-export-trial.md) checks the exporter against the hardened listener and settles where the message types come from.

### 2026-12-29: from Usage export trial

From [Usage export trial](30-usage-export-trial.md). `brig-proto` takes the OpenTelemetry message types from four upstream `.proto` files (logs service, logs, common, resource), copied in and generated by a second `tonic-prost-build` run that leaves them on tonic's ordinary codec; the strict codec is named only in the run for Brig's own files. No `protoc` is needed. The published crate is not used: it would add 8 crates, the OpenTelemetry SDK among them, and switch on tonic's client `channel` feature. The logs service mounts on the Worker listener by path, behind the token layer, with its own decode cap, as the Attachment upload does. The listener is built without gzip, so a compressed export is refused before it is read and the cap measures uncompressed bytes. The probe's server with the service added is kept as [a patch](../prototypes/usage-export-trial/probe.patch).

### 2026-12-29: from Coordinator interface: host half

From [Coordinator interface: host half](32-coordinator-interface-host-half.md). `brig-domain`'s path matcher is built on `globset` 0.4 (six crates, the only globbing entry on blessed.rs) with `literal_separator` on, behind a validator of our own that refuses `{`, `}` and `\`; it is compiled through `GlobSetBuilder::build()`, because `Glob::compile_matcher()` panics on an oversized pattern. Two settings join the configuration file: the command that opens the Operator's browser (`xdg-open`, or `open` on macOS) and the age at which ended Tasks are folded (two weeks). The Coordinator now runs a second command from its configuration, so tests need a stand-in for it beside the stand-in Alert command. The board follows a feed inside the process, and the socket carries no stream. Board sessions are stored hashed and outlive a restart.

### 2026-12-29: from Interface limits and refusals

From [Interface limits and refusals](33-interface-limits-and-refusals.md). Six things for the skeleton. No request has a `map` field, which replaces the ordered-map rule; a unit test in `brig-proto` walks the generated descriptors and enforces the schema rules. The protocol version is one whole number in a request header. A Worker port takes 16 connections, not 8, and a connection that has not finished the HTTP/2 handshake in 10 seconds is closed by our own code in the accept loop, because tonic has no timer for it. The deadline on shutdown is 5 seconds, after held calls are answered "try again"; tonic by itself waits for every call and for silent connections without limit. A Refusal is a status with one typed detail message of at most 4 KiB, which travels as response headers and must stay under the client's 16,384-byte limit. The configuration file gains five keys: `attachment_bytes`, `attachments_per_claim`, `worker_calls_per_minute`, `usage_rows_per_hour` and `worker_ports`.

From [Host CLI and the Lead's skills](34-host-cli-and-lead-skills.md). Three things for the build. `brig` embeds the Lead's two skills, `brig` and `brig-plan`, beside the kits; `brig skill install` writes them under `~/.claude/skills/` and `cargo xtask install` runs it. The Coordinator runs as `brig coordinator run` in the foreground, with no service file shipped. The host CLI's exit codes are 0 done, 1 refused by the Coordinator, 2 bad usage and 3 Coordinator not reachable, and every reading command takes `--json`.
