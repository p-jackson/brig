## Agent skills

### Issue tracker

New tickets are GitHub issues in `p-jackson/brig`, with their blocking edges as native issue dependencies. The v1 spec and the finished build tickets 01 to 16 stay as local markdown under `.scratch/`. Before starting work on a ticket, claim it by assigning it to the account `gh` is signed in as (`@me`), and never start one that already has an assignee. See `docs/agents/issue-tracker.md`.

### Domain docs

Single-context: one `GLOSSARY.md` and `docs/adr/` at the repo root. See `docs/agents/domain.md`.

## Checks

`cargo xtask ci` runs every check the repository has, except fuzzing. It must pass before work is finished. The first run builds its own tools into `.tools/`.

After changing a `query!` or a migration, run `cargo xtask prepare` and commit what it writes to `.sqlx/`. A migration that has been committed is never edited: add another one.

`brig coordinator run`, and so most of the CLI tests, needs the board's assets beside the binary. `cargo xtask ci` puts them there. To run without it, run `cargo xtask assets` first, and again after changing a file in `crates/brig-board/assets/`.

`cargo xtask build` makes the one `brig` that carries its assets, the kits and `brig-worker`, in `target/release/brig`. The ignored tests in `crates/brig/tests/cli/` run that file, because `brig worker add` refuses in a build that carries no `brig-worker`. `cargo xtask ci` builds it first. To run them alone, run `cargo xtask build` first, and again after changing `brig`, `brig-worker` or a kit.

What decodes, checks or renders something a Worker sent has a fuzz target in `fuzz/`: a file in `fuzz_targets/`, its `[[bin]]` in `fuzz/Cargo.toml` and a corpus in `corpus/<target>/`, which is a few named seeds and not what a run discovered. `cargo xtask ci` lints each and checks that it has those, and fuzzes nothing: a weekly job on GitHub does that. After adding or changing a target, run that one once with `cargo xtask fuzz <target>`, which takes 60 seconds or `--seconds <n>`. An input that crashed a target joins its corpus with the fix.

## Pull requests

When a pull request adds or changes UI, its description includes screenshots of every state it adds or changes, in light and dark. Take them from the running program and upload them with `gh pr create --attach` or `gh pr edit --attach`; don't commit them.

## No comments

Hand-written Rust and TypeScript in this repository carries no comments, tests and build scripts included. SQL, TOML and shell follow the same rule by convention.

The exceptions, which are allowed and never required:

- `///` documentation on an item a library crate exports, and one `//!` paragraph at a library crate's root. The programs (`brig`, `brig-worker`, `xtask`) and the test crates (`brig-testkit`) export nothing and carry none.
- Documentation on services, methods, messages and fields in the `.proto` files.
- TypeScript's `@ts-expect-error` with its description. `@ts-ignore` and `eslint-disable` are banned.

A Rust lint is suppressed only with `#[expect(…, reason = "…")]`, which carries its reason in the attribute.
