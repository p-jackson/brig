# topcoat-probe

Throwaway probe of `topcoat` 0.12.1 (tokio-rs), built 2026-12-28 to answer planning questions about a
strict-CSP live board, pages in a library crate, moving/embedding the asset bundle, extra listeners,
page tests and build facts. Nothing here is product code. It builds on
[`../../research/topcoat.md`](../../research/topcoat.md) and does not repeat what that verified.

Only sources are kept here. `target/`, `pw/node_modules/`, `pw/browsers/`, `tools/` and `run/` are
created when you rerun it (they are in `.gitignore`).

Versions used: rustc/cargo 1.100.1, `topcoat` 0.12.1, `topcoat-cli` 0.12.1, hyper 1.13.1, hyper-util 0.1.22,
h2 0.4.21, tokio 1.55.1, tower-http 0.6.11, Node 25.1.0, Playwright 1.66.1, headless Chromium 161.0.8219.4.
Machine: Ryzen 5 2600 (12 threads), Linux, with other sessions compiling at the same time (timings are noisy).

## Layout

| Path | What |
| --- | --- |
| `board/` | Library crate: every `#[page]`/`#[route]`, the `#[shard]`, the `asset!` declarations, `assets/`, and `tests/page.rs` (question E) |
| `server/` | Binary crate: builds the router with `.discover()`, attaches the CSP header, serves. `build.rs` embeds a bundle when `PROBE_EMBED_ASSETS` is set. `src/bin/noref.rs` and `externref.rs` are the question B controls |
| `pw/probe.mjs` | Headless Chromium run of the board page: per phase, what worked and which violations fired; kills and restarts the server |
| `pw/page.mjs` | Loads one path and reports violations (used for `/control` and `/streamed`) |
| `pw/shutdown.mjs` | Question D: three listeners, one SIGTERM |
| `pw/upgrade.mjs` | A tab left open while binary A is replaced by binary B on the same port |
| `scripts/headers.sh` | Status and CSP header of each kind of response |
| `scripts/single-binary.sh` | Question C.3: the two-pass embedded build |
| `h2check/` | Never built; `cargo tree -i h2` per Topcoat feature set |

Server environment variables are documented at the top of `server/src/main.rs`.

## Rerun

```sh
cargo install topcoat-cli@0.12.1 --locked --root "$PWD/tools"
export PATH="$PWD/tools/bin:$PATH"
(cd pw && export PLAYWRIGHT_BROWSERS_PATH="$PWD/browsers" && npm install && npx playwright install chromium-headless-shell)
export PLAYWRIGHT_BROWSERS_PATH="$PWD/pw/browsers"

topcoat asset bundle -p server --bin server            # builds target/debug/server and target/debug/assets

# A: strict CSP (binds 127.0.0.1:<port>; the script starts, kills and restarts the server itself)
(cd pw && node probe.mjs ../target/debug/server 47801 strict-tower)
(cd pw && PROBE_SKIP_DISCONNECT=1 PROBE_CSP_VIA=layerfn node probe.mjs ../target/debug/server 47802 strict-layerfn)
PORT=47803 ./target/debug/server & sleep 1; bash scripts/headers.sh http://127.0.0.1:47803
(cd pw && node page.mjs http://127.0.0.1:47803 /control && node page.mjs http://127.0.0.1:47803 /streamed); kill %1

# B: discovery with and without a reference to the library crate
cargo build -p server --bins && ./target/debug/noref && ./target/debug/externref
topcoat asset list -p server --bin noref; topcoat asset list -p server --bin externref
cargo build --release -p server --bins && ./target/release/noref && ./target/release/externref

# C: moved bundle, then the two-pass single binary
topcoat asset bundle -p server --bin server --release
mkdir -p run/dist run/moved && cp target/release/server run/dist/ && cp -r target/release/assets run/moved/bundle
PORT=47804 PROBE_ASSETS_DIR="$PWD/run/moved/bundle" run/dist/server
bash scripts/single-binary.sh
mkdir -p run/single && cp target/release/server run/single/ && PORT=47805 PROBE_EXTRACT_DIR="$PWD/run/single/x" run/single/server

# D
mkdir -p run
(cd pw && node shutdown.mjs ../target/debug/server 47810 47811 "$PWD/../run/plain.sock" with-tab)

# E
cargo test -p board

# F
(cd pw && PROBE_SKIP_DISCONNECT=1 PROBE_HTTP1_ONLY=1 node probe.mjs ../target/debug/server 47817 h1only)
(cd h2check && for f in no-serve no-serve-runtime defaults; do cargo tree --features $f -i h2; done)
```

## Findings

Each item is **observed** (run here), **inferred** (from source or from another observation) or **not done**.

### A. Strict CSP

Policy served: `default-src 'none'; script-src 'self'; style-src 'self'; img-src 'self' https:; connect-src 'self'; form-action 'self'; base-uri 'none'; frame-ancestors 'none'`

- **observed** The board page (runtime script, one `#[shard]` with one `live!` region, one `asset!` script, one `asset!`
  stylesheet, one `<form method="post">`, no `$(…)`, no `@event`) works completely under that exact policy with
  **zero `securitypolicyviolation` events and zero console errors**. No relaxation was needed. Per phase:
  first render ok (stylesheet applied, own script ran, untrusted `<script>`/`onerror` text rendered as text and did not run);
  WebSocket `ws://127.0.0.1:<port>/` connected and received a `snapshot` frame; `curl -X POST /api/bump` appeared in the
  page 35 to 53 ms later, morphed in place (JS properties set on the existing `<ul>` and `<li>` survived);
  form POST got `303` then `GET /` 200, new state shown, stylesheet colour applied, WebSocket reconnected.
- **observed** How the header was attached, two ways, both leave the page working:
  - tower: `.layer(TowerLayer::new(SetResponseHeaderLayer::overriding(CONTENT_SECURITY_POLICY, value)))`
    (`tower` feature + `tower-http` `set-header`). Header present on 200 pages, assets, 303 and the plain POST.
    **Absent on router-generated 404, 405 and 400**, and on the `101` WebSocket upgrade.
  - Topcoat's own: `LayerFn::new(None::<&str>, f)` where `f` does
    `match next.run(cx, body).await { Ok(r) => r, Err(e) => e.into_response(cx)? }` and then inserts the header.
    Present on everything above including 404/405/400; still absent on `101`.
  - **inferred** A handler panic becomes a 500 in `Router::handle_with` (`catch_unwind`), outside every layer, so
    neither way puts the header on it.
- **observed** No inline `<script>` in any response for the live-only page. `GET /` is not even chunked
  (`content-length: 833`); its only scripts are `<script type="module" src="/_topcoat/assets/topcoat-….js" data-topcoat-usize-bits="64">`
  and ours. Updates travel as JSON WebSocket frames (`{"run":1,"frame":{"t":"swap","region":"…","html":"…"}}`).
- **observed** `new Function` is not reached: a counting `Proxy` on `window.Function` saw 0 calls through first render,
  live update and form post, with the policy on and with it off. The runtime loads and runs without `'unsafe-eval'`.
- **observed** `connect-src 'self'` covers the runtime's WebSocket in Chromium 161; no explicit `ws://127.0.0.1:<port>` needed.
  Control: with `connect-src 'none'` the page logs `connect-src blocked=ws://127.0.0.1:<port>/` and never updates.
- **observed** Detector control (`/control`): inline `<script>`, `style="…"` and `new Function` from a same-origin script
  each fire (`script-src-elem blocked=inline`, `style-src-attr blocked=inline`, `script-src blocked=eval`, `EvalError`).
  (`page.evaluate` is not a valid eval control: DevTools-evaluated code is exempt.)
- **observed** Streaming control (`/streamed`, a `live!` that emits twice during the HTTP response): the body is chunked and
  ends with two inline scripts, the fixed `SWAP_SCRIPT` (`<script>\nwindow.topcoat ??= {\n    swap(id) {…` , 22 lines) and
  `<script>topcoat.swap("6e74b1d024af2aacc04c7c35ee21b343")</script>`. Under the strict policy both are blocked and the page
  stays on "loading". Smallest relaxation that made it work: two hash sources,
  `script-src 'self' 'sha256-JwvO2Fjtx/XR6J8TGK4ZJVtGUNI7IvaAa6Pjcih406k=' 'sha256-mYEGyIPYdA4/SjvcKtT5vRjO2aw5EdESq0fbHizhpYQ='`.
  The body was byte-identical across requests and across a restart of the same binary. The second hash is per region id;
  region ids changed between builds when lines moved (`fb91a5c3…` → `319ae63b…` → `23e032d5…` for the board region), so that
  hash is per region and per build. **inferred** A keyed loop of streamed regions would need one hash per item.
- **observed** No nonce hook: case-sensitive `nonce`, and any-case `content-security-policy`/`CSP`, match nothing in the
  0.12.1 crates' `src/`, `docs/` or the runtime bundle.
- **observed** Server killed (SIGKILL): the live socket closed within 8 ms; the page body stayed byte-identical; nothing
  changed on `<html>`/`<body>`; the runtime dispatched no event and defines no `window.*topcoat*` global; the only sign is
  Chromium's own console error `WebSocket connection to 'ws://…' failed`. Reconnect attempts at +1.0, +3.0, +7.0, +15.0 s
  (waits of 1, 2, 4, 8 s). Server restarted at +17 s on the same port: the page reconnected and showed the new process's
  state at +31 s, i.e. 14 s after the server was back.
- **observed** What our own script can do: the runtime exposes nothing, but a classic non-deferred script placed in
  `<head>` runs before the runtime module and can wrap `window.WebSocket` (`board/assets/board.js`). That set
  `data-probe-conn` to `up`/`down` correctly on connect, kill and reconnect, under the strict policy.

### B. Pages in a library crate

- **observed** Routes, the shard endpoint and all assets (including the runtime script) are discovered and bundled when
  everything Topcoat lives in `board` and `server` only calls `Router::builder().discover()`.
- **observed** A reference to the crate is needed. `noref` (lists `board` in `Cargo.toml`, never names it): 0 routes,
  0 assets. `externref` (only `use board as _;`): all routes, shard endpoint and assets. Using any item
  (`board::BoardState`) does the same. No per-route reference or function call is needed.
- **observed** Same results in `--release` with `lto = true`, `strip = true`; the release binary passed the full
  browser run under the strict policy.
- **observed** `topcoat asset bundle -p server` alone fails when the package has several binaries
  ("cargo produced multiple targets; pass --bin or --package…"); `-p server --bin server` works.

### C. Moving and embedding the bundle

1. **observed** `AssetBundle::load_dir(<absolute path>)` works with the binary and bundle copied to unrelated directories.
   Without it the moved binary exits: `no asset bundle at <dir of exe>/assets`.
2. **observed** `manifest.toml` holds only `version` and per asset `id`, `file`, `hash` (sha256), `content_type`. No file
   in the bundle contains an absolute path or build id. Debug and release manifests have the same entries (order differs).
   After a forced rebuild with no source change: manifest byte-identical, binary byte-identical. After changing unrelated
   Rust code in the same crate (new function above the `asset!` lines, new route): binary differs, manifest byte-identical.
   The *binary* does contain each asset's absolute source path (that is how the bundler finds files).
   **inferred** from `AssetId::new`: an id depends only on crate name, path relative to `Cargo.toml`, and options.
3. **observed** The two-pass build works. `scripts/single-binary.sh`: pass 1 `topcoat asset bundle … --release --out target/embed-stage`;
   pass 2 `PROBE_EMBED_ASSETS=target/embed-stage cargo build --release …`. The pass-2 binary, copied alone to an empty
   directory, wrote 5 files (byte-identical to the stage) and passed the full browser run under the strict policy.
   Cost: 26 lines of `build.rs`, about 17 lines in `main.rs`, 2 commands. Size 3,050,232 → 3,105,712 bytes (bundle is 50,581).
   Fragile points, all observed:
   - Editing an asset file's content triggers **no** cargo rebuild (`Finished` in 0.1 s). Pass 2 run alone after such an
     edit silently ships the old file under the old name. Pass 1 cannot be skipped.
   - The bundler rewrites `manifest.toml` on every run even when nothing changed (asset files keep their mtime). With
     `rerun-if-changed=<dir>` that forces one pass-2 relink (27 s with LTO) after every bundling; a second pass 2 is a no-op.
   - Each pass flips the env var, so a full two-pass run is two links of `server` (54 s here).
   - Rescanning the pass-2 binary with the bundler finds the same 4 declarations and writes an identical manifest; the
     embedded copies are not picked up as extra assets.
   - Pass 2 before pass 1 fails in `build.rs` by design (directory missing).

### D. Listeners

- **observed** One tokio runtime: Topcoat router on a self-bound `TcpListener` via `topcoat::serve_until(listener, RouterService, signal)`,
  plus a plain hyper HTTP/1.1 service on a second TCP port and on a unix socket. All three answered. One SIGTERM
  (a `watch` channel) stopped all three; exit code 0 in 3 to 4 ms; both ports refused afterwards; socket file removed (by our code).
- **observed** With a browser tab holding the live WebSocket, shutdown still took 4 ms (default 30 s `shutdown_timeout`
  did not come into play); the tab's socket closed 2 ms after SIGTERM.

### E. Page tests under `cargo test`

- **observed** `Router::handle` on the live page needs two things or it returns 500: an asset config
  ("attempted to access the asset config, but none was registered") and `.layer(RuntimeLayer::new())`
  ("the browser runtime is not set up on this router").
- **observed** Smallest thing that works, with no bundle directory and no CLI: a stub catalog,
  `.assets(AssetConfig::hosted_at("/stub", Manifest { version: 1, assets }))`, where `assets` has one `ManifestEntry` per
  asset id. The ids can be listed by hand (`topcoat::runtime::SCRIPT.id()`, `BOARD_JS.id()`, …) or taken from
  `RawAsset::find_in_binary(&fs::read(current_exe())?)`, which needs no list. See `board/tests/page.rs`.
- **observed** `AssetBundle::load_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/../target/debug/assets"))` also works and
  additionally serves the asset routes, but needs `topcoat asset bundle` to have run.
- **observed** The live page's body completes under `handle` (no hang), contains the current list and no inline script.
  A POST to the form route returns 303 and the next GET shows the new state.

### F. Build facts (features: `asset discover router runtime serve view tower`, no defaults)

- **observed** Clean debug build of `server`: 20.2 s wall (90 s CPU). Clean release (`lto = true`, `strip = true`): 49.8 s wall (153 s CPU).
- **observed** After editing one view in `board`: debug 1.45 s; `topcoat asset bundle` 1.7 s (0.34 s when nothing changed); release 29.2 s.
- **observed** `Cargo.lock`: 188 packages (119 distinct crates in `server`'s normal+build tree).
- **observed** Binary: debug 64,120,096 bytes; release 3,050,232 bytes.
- **observed** `h2` 0.4.21 is in the graph, via `hyper` ← `topcoat-router`. It is there for every feature set that includes
  `serve` or `runtime` (`runtime` → `topcoat-router/websocket` → `serve` → hyper `http2`). Only `router view asset discover`
  without `runtime`/`serve` has no `h2` (about 74 crates; no server, no live regions). No feature switches HTTP/2 off.
- **observed** HTTP/1.1-only serving is possible without a feature: `RouterService` is a hyper `Service`, so
  `hyper::server::conn::http1::Builder::new().serve_connection(io, service).with_upgrades()` in our own accept loop
  (about 30 lines, `PROBE_HTTP1_ONLY=1`). The page passed the full browser run; `curl --http2-prior-knowledge` fails with
  "Error in the HTTP2 framing layer", whereas under `topcoat::serve_until` it gets `HTTP/2 200`.
  hyper-util's `GracefulShutdown` does not accept an http1 connection with upgrades, so shutdown is hand-rolled.
  **inferred** from source: this path loses `RemoteAddr` stamping and the `topcoat dev` ready notification.

### Not asked, but seen

- **observed** A tab left open across a server upgrade can go permanently stale. The generated shard endpoint
  (`/_topcoat/runtime/shards/<hash>`) changed whenever lines above the shard moved (4 different values during this probe).
  With binary A replaced by binary B on the same port, the old tab reconnected after 1 s, asked for A's path, got
  `{"t":"error","status":404}`, logged `[topcoat] Error: Connected render failed: 404`, and never updated again while its
  socket stayed open. With `#[shard("/board/tasks")]` the same test recovered: new snapshot at +1 s, later swaps applied.
  (The probe source keeps the unpinned `#[shard]`; change that line to reproduce the pinned case.)
- **observed** `asset!` paths starting with `./` are relative to the source file, not the crate; bare paths are relative to
  `Cargo.toml`. Bare boolean attributes do not parse in `view!` (`defer` must be `defer=""`).
- **observed** The bundler deletes files that are no longer referenced from its output directory.
