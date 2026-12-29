# 10: The board's frame

**What to build:** The Coordinator serves a web page on the board's port. The page shows the Coordinator's status in a live region that updates by itself, under the full content security policy, and it greys out behind a red banner when the Coordinator goes away. Playwright tests drive it against a real Coordinator. This is the frame every board view is later built in; it has no session yet and shows nothing a Worker wrote.

**Spec:** [Topcoat rules](../../v1-spec/spec.md#topcoat-rules), [A lost connection](../../v1-spec/spec.md#a-lost-connection), [One layer, three doors](../../v1-spec/spec.md#one-layer-three-doors), [Tests](../../v1-spec/spec.md#tests) and [Linting and comments](../../v1-spec/spec.md#linting-and-comments).

**Settled with the Operator:** The board's port is the setting `board_port`, 24700 by default, or `os`. When it is taken the Coordinator refuses to start. The spec says so under [Listeners](../../v1-spec/spec.md#listeners) and [Configuration and paths](../../v1-spec/spec.md#configuration-and-paths).

**Blocked by:** [05](05-database-migrations-and-injected-clock.md).

**Status:** resolved

- [x] The board's port is served by the same process as the unix socket and the Worker ports, and stops on the same signal. Nothing is mounted inside anything else.
- [x] Topcoat is pinned exactly at 0.12.1. `topcoat-cli` at the same version is installed by `xtask` into the repository's own tools directory.
- [x] The pages live in `brig-board`, and `brig` references that crate once so that Topcoat finds them.
- [x] One page shows the Coordinator's version and how long it has been up, in a live region on a fixed path. It updates with no reload when the feed inside the process says the status changed, and reads through the same function `brig status` uses.
- [x] Live regions only: no streamed responses, runtime expressions or inline event handlers.
- [x] Every response carries the content security policy exactly as the spec words it, attached by the layer that also covers the router's own error pages. A test shows it on a page that does not exist.
- [x] The lost-connection script is a small classic script placed before Topcoat's runtime that wraps `WebSocket`. When the connection is lost a red banner gives the time of the last known state, the board turns grey, and every button that changes something is disabled.
- [x] `board-tests/` is an npm project with Playwright on Chromium only, TypeScript with `strict`, `noUncheckedIndexedAccess` and `exactOptionalPropertyTypes`, linted with typescript-eslint's strict type-checked rules.
- [x] A small ESLint rule fails on any comment in TypeScript. `@ts-expect-error` with its description is allowed; `@ts-ignore` and `eslint-disable` are banned.
- [x] Each test file runs the scenario program, then starts a real Coordinator on the home it produced and a free port.
- [x] Every test fails on any content security policy violation.
- [x] The lost-connection test kills the Coordinator and sees the banner, the grey board and the disabled buttons.
- [x] Page tests run in-process with a stub asset catalog, so they need no bundle.
- [x] A plain `cargo build` loads assets from beside the binary. `cargo xtask ci` runs the asset build and Playwright.
- [x] Not here: board sessions, the one-time link, and the `Host` and `Origin` checks. They are the next board slice, and no view of Tasks or Workers is added before it.

## Comments

### 2026-12-29: built

- **The port** is opened before the Worker ports, so a Worker whose stored port is the same number shows as port taken and the board still works. The log line at start gives the board's address, which is how the tests find a port the operating system chose. `brig status` does not show it.
- **Who serves what.** `brig_coordinator::run` opens the port and is handed the board as a function, because `brig-coordinator` may not depend on `brig-board`. `brig` calls `brig_board::Board`, and that is the one reference Topcoat needs to find the pages.
- **`Coordinator` is public now.** `status()` is what both `brig status` and the page read. `updates()` is the feed; the only `Update` in it is `Status`, told every minute beside the "last alive" time. The page shows whole minutes, so it never shows seconds that have stopped. Later tickets add an `Update` for a Task, a Worker or a view.
- **The connections** are served by a loop of our own in `connections.rs`, not by `topcoat::serve_until`. That is where the policy is attached. A failed accept is logged and tried again after a second, where Topcoat's own loop would end the server and the Coordinator with it. It speaks HTTP/1.1 only. It stops with the other listeners, under the one 5-second limit in `server.rs`.
- **The live region** is at `/board/status`.
- **The policy** is on every answer the router gives. No layer could do that: Topcoat refuses a request from another origin before any layer runs, and turns a panic into a 500 after them all. The spec now says it is attached outside the router.
- **The lost-connection script** takes the time of the last known state to be when the socket closed, and clears the banner on the first message after it is back that carries content. An error message leaves the banner, because the page still shows the old state. It disables the buttons of forms that post. Nothing else on the board can change anything, since there are no inline handlers and no route that changes on a GET. The page has no such button yet, so the tests add one to the page.
- **Assets.** `cargo xtask assets` builds `brig` and puts the bundle in `target/debug/assets`. Without it `brig coordinator run` refuses to start and names that command, and so most of the CLI tests fail. Editing an asset file needs it again. `--release` does the same for a release build. A bundle that lacks an asset the board names, or its file, also refuses the start; one with an older version of a file is not noticed. `Board::load` is where [11](11-three-step-build-and-install.md) puts the embedded bundle.
- **`cargo xtask ci`** now needs Node.js. The browser goes to `.tools/playwright`. It is the headless shell of Chromium only.
- **Two programs in `brig-testkit`** serve the browser tests. `scenario <name> <directory>` makes a Brig home, and so far knows only `empty`. `coordinator-with-set-clock` is the Coordinator and the board with a clock that moves by the seconds written to its input, so the test of a live update does not wait a minute. Every other browser test runs `brig` itself.
- **TypeScript is 6.0**, because typescript-eslint does not take 7 yet.
