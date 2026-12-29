# 11: The three-step build, `cargo xtask install` and `brig skill install`

**What to build:** `cargo xtask build` produces one `brig` file that carries everything it needs: the `brig-worker` binary for the Sandbox, the kits, the Lead's skills and the board's asset bundle. The Operator installs Brig from source with `cargo xtask install`, and the binary works when copied alone to another directory. The kits and the Lead's skills are placeholders here; their content comes with the tickets that write them.

**Spec:** [Building and distributing](../../v1-spec/spec.md#building-and-distributing), [Platforms](../../v1-spec/spec.md#platforms), [10.2 The Lead's skills](../../v1-spec/spec.md#102-the-leads-skills) and [8.5 `brig status`](../../v1-spec/spec.md#85-brig-status).

**Blocked by:** [06](06-worker-port-answers-hello.md), [10](10-board-frame.md).

**Status:** resolved

- [x] `cargo xtask build` runs three steps: build `brig-worker` as a static Linux musl binary for the host's architecture (`x86_64-unknown-linux-musl` or `aarch64-unknown-linux-musl`); build `brig` and bundle its assets; rebuild `brig` with both embedded by `build.rs`, as a second link in release builds only.
- [x] The first two steps are never skipped, because editing an asset file triggers no cargo rebuild.
- [x] The one `brig` embeds `brig-worker`, the `brig-worker` kit (the binary and the Worker's two skills, as placeholders), the Lead's two skills (as placeholders) and the asset bundle. The `gh stack` kit arrives with `brig worker add`.
- [x] At start `brig` writes the kits and assets under its data directory, in a directory named by a hash of their content. A second start writes nothing new.
- [x] The built binary, copied alone to another directory and started on an empty Brig home, serves the board with its assets and unpacks a `brig-worker` that answers `hello`.
- [x] Plain `cargo build`, `cargo check` and the editor still work. A build with nothing embedded loads assets from beside the binary, and `brig` can tell that nothing is embedded, which `brig worker add` will later refuse on.
- [x] `cargo xtask install` builds the release binary, copies it to `~/.local/bin/brig` and runs `brig skill install`.
- [x] `brig skill install` writes the Lead's skills to `~/.claude/skills/brig/` and `~/.claude/skills/brig-plan/`, overwriting what is there.
- [x] `brig status` says whether the installed Lead's skills differ from the ones in the binary, and still says so when the Coordinator is not running.
- [x] `cargo xtask ci` runs the `brig-worker` build, and a test checks that the result is a static binary.
- [x] If `brig-worker` does not build on a Mac with `rust-lld`, the fix is confined to `xtask`.

## Comments

### 2026-12-29: built

- **The three steps** are in `xtask`'s `distribution.rs`. The first two put their results in `target/embed`, which is emptied before each build. The third builds `brig` with `BRIG_EMBED` naming that directory. `build.rs` lists every file in it, adds the kits from `crates/brig/kits`, and writes the list that `embedded.rs` includes. Without `BRIG_EMBED` the list is `None`, which is how `brig` tells that nothing is embedded. The result is `target/release/brig`, or wherever Cargo's target directory is: `xtask` asks Cargo where it put each program.
- **`brig-worker`** is linked with `rust-lld` on both hosts, so Linux tries what a Mac needs. The Operator's own `RUSTFLAGS` do not reach this build, because they may be meant for another linker. It has not been built on a Mac. The target, the linker and the check that the result is static are all in `worker_program.rs`, so another linker is a change there. The check reads the program's headers and refuses one that names an interpreter or is for another architecture. It runs in every `cargo xtask build`, not only in `ci`. The build runs `rustup target add` for the host's musl target.
- **Unpacking** happens in `brig coordinator run`, before the Coordinator takes its socket. The directory is `<data directory>/<hash>`, with `assets/` and `kits/brig-worker/` in it. Every start compares each file with the embedded one and writes only those that are missing, damaged or have lost their executable bit, so a start that was cut short is finished by the next. Each file is written beside its place and renamed into it. Directories of older builds are left: nothing removes them yet.
- **The hash is of everything unpacked,** so it changes with the board's assets too. It is not the kit hash that `RegisterWorker` takes. The ticket that adds `brig worker add` has to work that out from the kit alone, and to call `embedded::unpack` itself.
- **The kit has no kit file or Dockerfile yet,** only the binary and the two placeholder skills, so sbx cannot attach it.
- **The Lead's skills** are in `crates/brig/skills` and are compiled into every build, plain ones included. The placeholders tell Claude Code that they hold no instructions.
- **`brig skill install`** writes over its own files and leaves anything else in those directories.
- **`brig status`** compares the installed skills with those in the `brig` that was run, not in the Coordinator. In `--json` it is `lead_skills`: `current`, `different` or `not_installed`. One skill missing is `different`.
- **`cargo xtask install`** renames the new program into place, so it works while the old one is running. The Coordinator has to be restarted by hand.
- **`cargo xtask ci`** does the whole three-step build in release and then runs the one ignored test, `one_file`, on the file it makes, copied alone to another directory. A plain `cargo test` skips that test. The macOS job does the same, without running `brig-worker`, which is a Linux program.
- **Tests** run `brig` with `HOME` in the Brig home, so the Operator's own skills do not show in `brig status`.
