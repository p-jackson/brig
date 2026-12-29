# 01: A workspace that passes `cargo xtask ci`

**What to build:** The Brig repository becomes a Rust workspace that an agent or the Operator can check with one command. `cargo xtask ci` runs on a fresh checkout, on the Operator's machine and inside a Sandbox, and passes. The eight crates exist as stubs with the dependency order the spec fixes, so every later ticket has a place to put its code and a gate to pass.

**Spec:** [14. Engineering baseline](../../v1-spec/spec.md#14-engineering-baseline) and [16. The first implementation step](../../v1-spec/spec.md#16-the-first-implementation-step).

**Blocked by:** None (can start immediately).

**Status:** resolved

- [x] The eight crates exist: `brig-proto`, `brig-domain`, `brig-coordinator`, `brig-board`, `brig`, `brig-worker`, `brig-testkit` and `xtask`. Each depends only on the crates above it in the spec's table, and `brig-worker` depends on `brig-proto` only.
- [x] One `[workspace.lints]` table is inherited by every crate: `unsafe_code = "forbid"`; clippy `all` and `pedantic` with a short allow list; outside tests `unwrap_used`, `expect_used`, `panic`, `indexing_slicing`, `todo`, `unimplemented` and `dbg_macro` denied; a suppression is `#[expect(…, reason = "…")]` only, enforced by `allow_attributes` and `allow_attributes_without_reason`.
- [x] Warnings are denied by `cargo xtask ci`, not on every local build.
- [x] `rust-toolchain.toml` names one exact stable release, with edition 2024. `Cargo.lock` is committed and every command `xtask` runs uses `--locked`.
- [x] `cargo xtask ci` runs `cargo fmt --check`, the lints, `cargo-deny` (advisories, a licence allow list, crates.io as the only source, bans), Cargo's `unused_dependencies` lint, `typos`, the tests under `cargo-nextest`, and the `brig-worker` dependency check.
- [x] The `brig-worker` dependency check fails when its dependency tree holds another crate of ours, sqlx or Topcoat. A test of the check proves it fails.
- [x] The checks leave `.scratch/` alone: the prototypes there hold comments, their own lock files and their own spelling.
- [x] A GitHub Actions workflow calls `cargo xtask ci` on Linux x86_64 for every push, and has a macOS job that runs only when started by hand.
- [x] `CLAUDE.md` states the no-comments rule with its exceptions, beside what the file already says about the issue tracker and the domain documents.
- [x] `fuzz/` and `board-tests/` are not made here. They arrive with [08](08-fuzzing-in-ci-first-targets.md) and [10](10-board-frame.md).

## Comments

### 2026-12-29: built

- **The repository is public and under GPL-2.0-or-later**, on the Operator's word. The spec's "A private GitHub repository" ([CI](../../v1-spec/spec.md#ci)) is out of date.
- **The licence allow list** holds Apache-2.0, MIT and Unicode-3.0, which is all the present tree needs. A new entry has to be compatible with the GPL. A dependency that is Apache-2.0 only, as prost is, makes the built program GPL version 3 or later in effect, because Apache-2.0 is not compatible with version 2.
- **Tools.** `cargo xtask ci` builds `cargo-deny`, `cargo-nextest` and `typos` at exact versions into `.tools/`, which git ignores. A later tool joins the list in `crates/xtask/src/tools.rs`.
- **`--locked`** is on every Cargo command that takes it. `cargo fmt` and `typos` do not.
- **Stub crates** name a dependency with `use brig_domain as _;`, so that the unused dependency lint accepts it before there is code. The line goes when the crate uses the dependency for real.
- **Two limits of the lints.** Cargo's `unused_dependencies` does not look at `[dev-dependencies]`. Clippy counts as a test only a `#[test]` function or something under `#[cfg(test)]`, so a helper function in a `tests/` file needs a `#[cfg(test)]` module around it before it may call `unwrap`.
- **Not run yet:** the GitHub workflow, because nothing has been pushed, and `cargo xtask ci` inside a real Sandbox or on a Mac.
