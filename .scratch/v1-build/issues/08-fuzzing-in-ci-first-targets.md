# 08: Fuzzing in CI with the first targets

**What to build:** The first two security-specific pieces of the Worker port are fuzzed on every CI run: the token check, and the decoding of a Worker's request with its checked conversion. The harness is in place so that each later decoder, validator and renderer adds a target and nothing else.

**Spec:** [Fuzz targets](../../v1-spec/spec.md#fuzz-targets), [Fuzzing](../../v1-spec/spec.md#fuzzing) and [CI](../../v1-spec/spec.md#ci).

**Blocked by:** [06](06-worker-port-answers-hello.md).

**Status:** resolved

- [x] `fuzz/` is a `cargo-fuzz` crate (libFuzzer with `arbitrary`) beside the workspace, with its own lock file.
- [x] It builds on a nightly toolchain pinned by date, which is used for fuzzing and for nothing else.
- [x] A target for the token check.
- [x] A target for the `Hello` request: the strict codec and the checked conversion into domain types, on arbitrary bytes.
- [x] Corpora are committed.
- [x] `cargo xtask ci` runs 60 seconds of each target and fails on a crash.
- [x] The workflow has a scheduled job that fuzzes for longer and re-checks advisories.
- [x] The comment check covers the fuzz crate.

## Comments

### 2026-12-29: built

- **The token check** is now one function in `brig-domain`, `TokenHash::admits`, which takes the `authorization` headers of a call. The gate used to read the header itself, in `brig-coordinator`, where a target could not reach it without the whole store. The target makes a token from arbitrary bits, edits the right header in arbitrary ways, and asserts that only exactly one unchanged header is admitted.
- **`Hello` has no checked conversion.** Its request carries nothing, so there is no domain type to convert it into. The target asserts that the strict codec accepts the empty message and nothing else. The first request with fields adds the conversion to its own target.
- **A new target** is a file in `fuzz/fuzz_targets/`, its `[[bin]]` in `fuzz/Cargo.toml` and a corpus in `fuzz/corpus/<target>/`. `xtask` finds it by itself, and fails if it has no corpus.
- **A corpus** is a few seeds written by hand and named for what they are, plus any input that once crashed the target. What a run discovers is not committed: the fuzzer finds it again in seconds, and hundreds of nameless files tell a reader nothing.
- **How it runs.** `cargo xtask fuzz` runs as many targets at once as there are processors, 60 seconds each unless `--seconds` says otherwise. An input that takes over 10 seconds counts as a failure. What a run discovers goes to `fuzz/target/corpus` and is tried again by the next run on the same machine, so the committed corpora do not change by themselves. A crashing input is left in `fuzz/artifacts/`, and the log prints it.
- **The nightly toolchain** is named in `fuzz/rust-toolchain.toml` and installed by `xtask`. The fuzz crate is formatted and linted on the stable one.
- **The lints** are a copy of the workspace's table, because a crate outside the workspace cannot inherit it. A test keeps the two the same.
- **The lock file** started as a copy of the workspace's, so the same versions are fuzzed as are shipped. Nothing keeps the two together: update both.
- **The scheduled job** runs on Saturdays at 14:17 UTC: `cargo xtask advisories`, for both lock files, then 30 minutes of each target. GitHub runs a schedule only from the default branch.
- **`cargo-deny`** covers the fuzz crate too. `libfuzzer-sys` is partly under NCSA, which `deny.toml` allows for that crate alone.
