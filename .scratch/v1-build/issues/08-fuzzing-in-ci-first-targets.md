# 08: Fuzzing in CI with the first targets

**What to build:** The first two security-specific pieces of the Worker port are fuzzed on every CI run: the token check, and the decoding of a Worker's request with its checked conversion. The harness is in place so that each later decoder, validator and renderer adds a target and nothing else.

**Spec:** [Fuzz targets](../../v1-spec/spec.md#fuzz-targets), [Fuzzing](../../v1-spec/spec.md#fuzzing) and [CI](../../v1-spec/spec.md#ci).

**Blocked by:** [06](06-worker-port-answers-hello.md).

**Status:** ready-for-agent

- [ ] `fuzz/` is a `cargo-fuzz` crate (libFuzzer with `arbitrary`) beside the workspace, with its own lock file.
- [ ] It builds on a nightly toolchain pinned by date, which is used for fuzzing and for nothing else.
- [ ] A target for the token check.
- [ ] A target for the `Hello` request: the strict codec and the checked conversion into domain types, on arbitrary bytes.
- [ ] Corpora are committed.
- [ ] `cargo xtask ci` runs 60 seconds of each target and fails on a crash.
- [ ] The workflow has a scheduled job that fuzzes for longer and re-checks advisories.
- [ ] The comment check covers the fuzz crate.
