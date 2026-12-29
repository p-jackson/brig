# 02: The comment check

**What to build:** `cargo xtask ci` enforces the Brig repository's no-comments rule for Rust. Someone who adds a comment to hand-written Rust, or documentation to an item no library exports, sees the check fail and name the file and line.

**Spec:** [Linting and comments](../../v1-spec/spec.md#linting-and-comments).

**Blocked by:** [01](01-workspace-that-passes-xtask-ci.md).

**Status:** ready-for-agent

- [ ] The check fails on any line or block comment in hand-written Rust, tests and build scripts included.
- [ ] `///` documentation on an item a library crate exports is allowed, and so is one `//!` paragraph at a library crate's root. Neither is ever required.
- [ ] Documentation attached to a non-exported item fails. So does any documentation in the programs and test crates, which export nothing.
- [ ] Generated code is not checked. Documentation inside `.proto` files is exempt.
- [ ] Text that only looks like a comment, such as `//` inside a string literal, does not fail.
- [ ] A failure names the file and line.
- [ ] The check runs as part of `cargo xtask ci` and has tests of its own for each case above.
- [ ] The rule for TypeScript arrives with [10](10-board-frame.md).
