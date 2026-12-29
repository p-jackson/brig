# 09: The `sbx` stand-in

**What to build:** A test can run any `brig` command that would call `sbx` without a Sandbox existing. A stand-in program takes `sbx`'s place on `PATH`, answers each call as the test scripted it, and lets the test read back exactly what `brig` asked for. Every later ticket that makes, opens or removes a Worker is tested through it.

**Spec:** [Tests](../../v1-spec/spec.md#tests).

**Blocked by:** [01](01-workspace-that-passes-xtask-ci.md).

**Status:** ready-for-agent

- [ ] The stand-in is a Rust program in `brig-testkit`. It is never shipped: not embedded in `brig` and not installed.
- [ ] The test harness puts it first on `PATH` under the name `sbx`.
- [ ] It records every call with its arguments and its environment, so a test can assert that a variable such as `SSH_AUTH_SOCK` was absent or that a value was passed by name and not on the command line.
- [ ] It answers from a per-test script: standard output, standard error and exit status for each call.
- [ ] A call the script does not expect fails the test with a message that names the call.
- [ ] A test of the stand-in itself proves the recording and the scripted answers.
- [ ] The stand-in Alert command, the stand-in for the command that opens the browser and the stand-in Worker that sends a Usage export arrive with the slices that need them.
