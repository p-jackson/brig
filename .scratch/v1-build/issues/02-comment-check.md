# 02: The comment check

**What to build:** `cargo xtask ci` enforces the Brig repository's no-comments rule for Rust. Someone who adds a comment to hand-written Rust, or documentation to an item no library exports, sees the check fail and name the file and line.

**Spec:** [Linting and comments](../../v1-spec/spec.md#linting-and-comments).

**Blocked by:** [01](01-workspace-that-passes-xtask-ci.md).

**Status:** resolved

- [x] The check fails on any line or block comment in hand-written Rust, tests and build scripts included.
- [x] `///` documentation on an item a library crate exports is allowed, and so is one `//!` paragraph at a library crate's root. Neither is ever required.
- [x] Documentation attached to a non-exported item fails. So does any documentation in the programs and test crates, which export nothing.
- [x] Generated code is not checked. Documentation inside `.proto` files is exempt.
- [x] Text that only looks like a comment, such as `//` inside a string literal, does not fail.
- [x] A failure names the file and line.
- [x] The check runs as part of `cargo xtask ci` and has tests of its own for each case above.
- [x] The rule for TypeScript arrives with [10](10-board-frame.md).

## Comments

### 2026-12-29: built

- **Where it lives.** `crates/xtask/src/comments.rs` finds comments and documentation; `crates/xtask/src/exports.rs` works out what a library exports, through module files and `pub use`.
- **A new library crate** joins `LIBRARIES` in `comments.rs`. Until it does, all its documentation is refused.
- **What is checked:** every `.rs` file in the repository, `fuzz/` included when it arrives. Hidden directories are skipped, and so is any directory Cargo has marked with a `CACHEDIR.TAG`, which is where generated code goes. Generated Rust written anywhere else would be checked.
- **Stricter than the spec says in words:**
  - `/** */` and `#[doc = "…"]` are refused everywhere, because the spec allows only `///` and `//!`.
  - Documentation on an `impl` block, or on the members of a trait implementation, is refused. Neither is an item a crate exports.
  - Documentation inside a macro call is refused, because the check cannot see what the macro makes of it.
- **One limit.** Of the conditions on an item, only a plain `#[cfg(test)]` is understood. A public item under any other `cfg` counts as exported.
- **TypeScript** is not covered here. Its rule is a box in [10](10-board-frame.md).
