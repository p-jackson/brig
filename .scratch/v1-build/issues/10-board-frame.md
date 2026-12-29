# 10: The board's frame

**What to build:** The Coordinator serves a web page on the board's port. The page shows the Coordinator's status in a live region that updates by itself, under the full content security policy, and it greys out behind a red banner when the Coordinator goes away. Playwright tests drive it against a real Coordinator. This is the frame every board view is later built in; it has no session yet and shows nothing a Worker wrote.

**Spec:** [Topcoat rules](../../v1-spec/spec.md#topcoat-rules), [A lost connection](../../v1-spec/spec.md#a-lost-connection), [One layer, three doors](../../v1-spec/spec.md#one-layer-three-doors), [Tests](../../v1-spec/spec.md#tests) and [Linting and comments](../../v1-spec/spec.md#linting-and-comments).

**Open point:** The spec does not say how the board's port is chosen. No configuration key names it, and unknown keys are refused. Settle this with the Operator before building, and write the answer into the spec.

**Blocked by:** [05](05-database-migrations-and-injected-clock.md).

**Status:** ready-for-agent

- [ ] The board's port is served by the same process as the unix socket and the Worker ports, and stops on the same signal. Nothing is mounted inside anything else.
- [ ] Topcoat is pinned exactly at 0.12.1. `topcoat-cli` at the same version is installed by `xtask` into the repository's own tools directory.
- [ ] The pages live in `brig-board`, and `brig` references that crate once so that Topcoat finds them.
- [ ] One page shows the Coordinator's version and how long it has been up, in a live region on a fixed path. It updates with no reload when the feed inside the process says the status changed, and reads through the same function `brig status` uses.
- [ ] Live regions only: no streamed responses, runtime expressions or inline event handlers.
- [ ] Every response carries the content security policy exactly as the spec words it, attached by the layer that also covers the router's own error pages. A test shows it on a page that does not exist.
- [ ] The lost-connection script is a small classic script placed before Topcoat's runtime that wraps `WebSocket`. When the connection is lost a red banner gives the time of the last known state, the board turns grey, and every button that changes something is disabled.
- [ ] `board-tests/` is an npm project with Playwright on Chromium only, TypeScript with `strict`, `noUncheckedIndexedAccess` and `exactOptionalPropertyTypes`, linted with typescript-eslint's strict type-checked rules.
- [ ] A small ESLint rule fails on any comment in TypeScript. `@ts-expect-error` with its description is allowed; `@ts-ignore` and `eslint-disable` are banned.
- [ ] Each test file runs the scenario program, then starts a real Coordinator on the home it produced and a free port.
- [ ] Every test fails on any content security policy violation.
- [ ] The lost-connection test kills the Coordinator and sees the banner, the grey board and the disabled buttons.
- [ ] Page tests run in-process with a stub asset catalog, so they need no bundle.
- [ ] A plain `cargo build` loads assets from beside the binary. `cargo xtask ci` runs the asset build and Playwright.
- [ ] Not here: board sessions, the one-time link, and the `Host` and `Origin` checks. They are the next board slice, and no view of Tasks or Workers is added before it.
