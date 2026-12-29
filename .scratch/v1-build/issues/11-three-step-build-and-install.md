# 11: The three-step build, `cargo xtask install` and `brig skill install`

**What to build:** `cargo xtask build` produces one `brig` file that carries everything it needs: the `brig-worker` binary for the Sandbox, the kits, the Lead's skills and the board's asset bundle. The Operator installs Brig from source with `cargo xtask install`, and the binary works when copied alone to another directory. The kits and the Lead's skills are placeholders here; their content comes with the tickets that write them.

**Spec:** [Building and distributing](../../v1-spec/spec.md#building-and-distributing), [Platforms](../../v1-spec/spec.md#platforms), [10.2 The Lead's skills](../../v1-spec/spec.md#102-the-leads-skills) and [8.5 `brig status`](../../v1-spec/spec.md#85-brig-status).

**Blocked by:** [06](06-worker-port-answers-hello.md), [10](10-board-frame.md).

**Status:** ready-for-agent

- [ ] `cargo xtask build` runs three steps: build `brig-worker` as a static Linux musl binary for the host's architecture (`x86_64-unknown-linux-musl` or `aarch64-unknown-linux-musl`); build `brig` and bundle its assets; rebuild `brig` with both embedded by `build.rs`, as a second link in release builds only.
- [ ] The first two steps are never skipped, because editing an asset file triggers no cargo rebuild.
- [ ] The one `brig` embeds `brig-worker`, the `brig-worker` kit (the binary and the Worker's two skills, as placeholders), the Lead's two skills (as placeholders) and the asset bundle. The `gh stack` kit arrives with `brig worker add`.
- [ ] At start `brig` writes the kits and assets under its data directory, in a directory named by a hash of their content. A second start writes nothing new.
- [ ] The built binary, copied alone to another directory and started on an empty Brig home, serves the board with its assets and unpacks a `brig-worker` that answers `hello`.
- [ ] Plain `cargo build`, `cargo check` and the editor still work. A build with nothing embedded loads assets from beside the binary, and `brig` can tell that nothing is embedded, which `brig worker add` will later refuse on.
- [ ] `cargo xtask install` builds the release binary, copies it to `~/.local/bin/brig` and runs `brig skill install`.
- [ ] `brig skill install` writes the Lead's skills to `~/.claude/skills/brig/` and `~/.claude/skills/brig-plan/`, overwriting what is there.
- [ ] `brig status` says whether the installed Lead's skills differ from the ones in the binary, and still says so when the Coordinator is not running.
- [ ] `cargo xtask ci` runs the `brig-worker` build, and a test checks that the result is a static binary.
- [ ] If `brig-worker` does not build on a Mac with `rust-lld`, the fix is confined to `xtask`.
