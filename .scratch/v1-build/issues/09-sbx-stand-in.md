# 09: The `sbx` stand-in

**What to build:** A test can run any `brig` command that would call `sbx` without a Sandbox existing. A stand-in program takes `sbx`'s place on `PATH`, answers each call as the test scripted it, and lets the test read back exactly what `brig` asked for. Every later ticket that makes, opens or removes a Worker is tested through it.

**Spec:** [Tests](../../v1-spec/spec.md#tests).

**Blocked by:** [01](01-workspace-that-passes-xtask-ci.md).

**Status:** resolved

- [x] The stand-in is a Rust program in `brig-testkit`. It is never shipped: not embedded in `brig` and not installed.
- [x] The test harness puts it first on `PATH` under the name `sbx`.
- [x] It records every call with its arguments and its environment, so a test can assert that a variable such as `SSH_AUTH_SOCK` was absent or that a value was passed by name and not on the command line.
- [x] It answers from a per-test script: standard output, standard error and exit status for each call.
- [x] A call the script does not expect fails the test with a message that names the call.
- [x] A test of the stand-in itself proves the recording and the scripted answers.
- [x] The stand-in Alert command, the stand-in for the command that opens the browser and the stand-in Worker that sends a Usage export arrive with the slices that need them.

## Comments

### 2026-12-29: built

- **Using it.** `SbxStandIn::new()` makes the stand-in, `expect(["stop", "w1"], &answer)` scripts one call, `command.envs(stand_in.environment())` puts it first on the `PATH` of whatever the test starts, and `calls()` reads back what was asked.
- **Matching.** An expectation names the first arguments of a call, so a test need not know a port or a path in advance. It answers one call and is then spent. When several fit, the one naming the most arguments answers, and among equals the one scripted first. A test that cares about the order or the full arguments checks them in `calls()`.
- **An unexpected call** gets a non-zero exit and a message on standard error, and the test fails when the `SbxStandIn` is dropped, even if `brig` swallowed the error. An expectation that no call used does not fail the test.
- **The recorded environment** is the whole one. The stand-in adds no variable of its own: it finds its test through the `sbx` it was called as, so a call with a cleared environment is recorded too. The records can hold the developer's own tokens, so only the owner can read the directory, and it goes when the test ends.
- **Building it.** Cargo does not build another package's programs for a test. The harness uses the stand-in it finds beside the test and otherwise has Cargo build it. `cargo xtask ci` always builds it. After an edit to the stand-in, `cargo test --package brig` alone uses the one built last.
- **Not recorded:** standard input and the working directory. Nothing has needed them yet.
