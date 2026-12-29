# Topcoat: what it is and what it offers for a live board

Research for ticket [04-topcoat](../issues/04-topcoat.md). Sources fetched 2026-12-27.

Every claim is tagged:

- **[verified]**: read in a primary source (crates.io API, the `tokio-rs/topcoat` repository at tag `v0.12.1`, the tokio blog) or observed by running a throwaway probe against the published crate.
- **[inferred]**: follows from verified facts but was not itself read or run.
- **[not found]**: looked for and absent.

Repository links point at tag `v0.12.1` (commit `61a939a`), the version on crates.io. Paths are relative to `https://github.com/tokio-rs/topcoat/blob/v0.12.1/`. `main` has moved on since (see section 1), so do not read `main` docs as a description of what `cargo add topcoat` gives you.

A local probe (a ~200 line Topcoat 0.12.1 app plus a Playwright script, built in a scratch directory outside this repo, rustc 1.100.1) backs the claims marked "probe". Its essential code is reproduced in sections 3 and 6 because the scratch directory is not durable.

## Short answer

Topcoat exists, is published by the tokio team under that name, and is a server-rendered full-stack Rust web framework. It has a first-class, built-in mechanism for exactly the board's core need: a `live!` region inside a `#[shard]` re-renders on the server when an in-process channel fires and the new HTML is pushed to every open tab over a WebSocket, with no hand-written JavaScript. The probe showed a JSON `POST` from a non-browser client updating an open page in about 10 ms.

The costs are maturity and tooling: version 0.12.1, self-described "early-stage and experimental", breaking changes in nearly every release, MSRV pinned to very recent stable, a mandatory asset-bundle directory beside the binary (so the `topcoat` CLI is needed in dev and CI), and no testing story yet.

## 1. Identity and status

**What it is.** "Topcoat is a modular, batteries-included Rust framework for building full-stack apps." All markup is rendered on the server by async Rust components; interactivity comes from a subset of Rust expressions that a macro translates to JavaScript, with no WebAssembly and no client build step. **[verified]** `README.md` lines 35-37 and "What makes Topcoat different"; `llms.txt` line 3.

**It is the tokio team's.** **[verified]**

- crates.io `topcoat`: repository `https://github.com/tokio-rs/topcoat`; owners `carllerche` (Carl Lerche) and `pikaju` (Julien Scholz); recent versions published by GitHub trusted publishing from `tokio-rs/topcoat`. Source: `https://crates.io/api/v1/crates/topcoat` and `https://crates.io/api/v1/crates/topcoat/owners`.
- Announced on the tokio blog, signed "Carl Lerche & Julien Scholz": `https://tokio.rs/blog/2026-07-22-announcing-topcoat`. Follow-up: `https://tokio.rs/blog/2026-09-24-topcoat-server-applications`.
- Only one crate named `topcoat` exists on crates.io; the `topcoat-*` crates (`topcoat-router`, `topcoat-view`, `topcoat-runtime`, `topcoat-cli`, ...) are its own sub-crates from the same workspace (`Cargo.toml` workspace members). No name collision to disambiguate. (The unrelated, long-dead Adobe "Topcoat" CSS library shares the name but is not a Rust crate. **[inferred]** from memory, not re-checked.)

**Facts.** **[verified]** unless noted.

| Item | Value | Source |
| --- | --- | --- |
| Repository | `https://github.com/tokio-rs/topcoat` (created 2026-04-03, 7.6k stars, 302 forks, not archived) | GitHub API `repos/tokio-rs/topcoat` |
| Latest version | 0.12.1, released 2026-11-10 | crates.io API |
| Licence | MIT | crates.io API; `LICENSE` |
| MSRV | `rust-version = "1.99"`, edition 2024 | `Cargo.toml` lines 93-102; crates.io `rust_version` |
| MSRV history | 1.95 (0.0.1 to 0.6.2), 1.98 (0.7.0 to 0.10.0), 1.99 (0.11.0 onward) | crates.io version list |
| Stated stability | "Early-stage and experimental. Expect breaking changes." The browser runtime is "highly experimental". | `README.md` line 37; `docs/runtime.md` line 3 |
| docs.rs | Builds for 0.12.1 | `https://docs.rs/crate/topcoat/0.12.1/status.json` |
| Docs | No book. Guides are Markdown under `docs/` (about 9,400 lines), included into rustdoc; an `llms.txt` summarises the API for agents. An mdBook site is an open PR (#612). | `docs/`; `llms.txt`; GitHub issues API |
| CLI | Separate crate `topcoat-cli` 0.12.1 (binaries `topcoat`, `cargo-topcoat`) | crates.io API; probe install |

**Release cadence.** 25 versions. 0.1.0 on 2026-07-16 to 0.12.1 on 2026-11-10: twelve minor versions in about 17 weeks, then nothing for 47 days. Nearly every minor release lists `[**breaking**]` entries; 0.12.0 alone has more than ten, including "require leading `cx: &Cx`" on every handler and component. **[verified]** crates.io version list; `crates/topcoat/CHANGELOG.md`. The July announcement's hello-world no longer compiles against 0.12 (handlers had no `cx`, signals were declared with `signal open = false;`). **[verified]** by comparing the blog post with `README.md`.

**`main` is ahead of the release and already breaking again.** Between `v0.12.1` and `main` (2026-12-08): "perf!: redesign view logic" (#626) and "perf(router)!: arena-style router allocator" (#620). A release PR "chore: release v0.13.0" (#602) is open, marking core, view, router and mail as API-breaking. **[verified]** GitHub commits and issues API. The guides this document leans on (`docs/view/live.md`, `docs/runtime.md`, `docs/runtime/shard.md`, `docs/router/*`, `docs/context.md`, `docs/asset.md`) are byte-identical between `v0.12.1` and `main`. **[verified]** `git diff --stat v0.12.1 main -- docs`.

**Size of the API surface.** Large. 20 crate directories (38 workspace crates counting grammar and macro crates), about 125k lines of Rust and 5.6k lines of TypeScript for the browser runtime. The facade crate has 12 default features and 34 in `full`. A fresh build of an app with default features resolves 207 packages and took about 25 s on this machine; `cargo install topcoat-cli` took 72 s. **[verified]** `crates/topcoat/Cargo.toml`; `wc`; probe.

**Known limitations relevant here.** All **[verified]** as open issues via the GitHub issues API on 2026-12-27 (49 issues, 44 PRs open):

- #167 "Figure out testing story" (opened by carllerche, no comments).
- #638 no way to serve assets embedded in the binary; an app with no assets still needs the bundle directory for the runtime script.
- #584 / PR #633: a handler error becomes a bare 500 with nothing printed to stderr. Confirmed in source: `crates/topcoat-router/src` at `v0.12.1` contains no `eprintln!` or `tracing` call.
- #637 a connected page gives no sign that its connection is down. Confirmed by probe (section 3).
- #635 live updates over the WebSocket are whole-region HTML, uncompressed.
- #636 a signal change restarts a running `live!` body.
- #540 a rerun removes DOM elements that a script added.
- #538 a nested shard can show stale content after a page rerun.
- #484 runtime expressions need `unsafe-eval` in a CSP (they are compiled with `new Function`; `crates/topcoat-runtime/browser/src/expression/compile.ts` line 11).
- #517 two Topcoat apps sharing one Cargo target directory wipe each other's asset bundle.
- #652 the shared build-download cache (Tailwind CLI, icon sets) is not found on Rust 1.100+; asset bundling itself is unaffected (probe ran on 1.100.1).
- #486 build times (37 s incremental reported for a ~5 kloc app) and weak rust-analyzer support inside macros.

## 2. Model

**Category.** A full-stack, server-rendered web framework: its own HTTP server, router, HTML templating/component layer, asset pipeline, and a small browser runtime. Not client-side WASM. Rendering is server HTML; the browser runtime morphs server-sent HTML into the page and runs macro-generated JavaScript for local interactivity. **[verified]** `README.md`; announcement post, "Reactivity without WebAssembly".

**Hello.** **[verified]** `docs/manual_setup.md`; `README.md`.

```rust
use topcoat::{Result, context::Cx, router::{module_router, page}, view::{View, component, view}};

#[tokio::main]
async fn main() {
    topcoat::start(module_router!().build()).await.unwrap();
}

#[page]
async fn home(cx: &Cx) -> Result<impl View> {
    Ok(view! {
        <!DOCTYPE html>
        <html><body>hello(name: "World")</body></html>
    })
}

#[component]
async fn hello(cx: &Cx, name: &str) -> Result<impl View> {
    Ok(view! { <h1>"Hello, " (name) "!"</h1> })
}
```

Dependencies: `cargo add topcoat` and `cargo add tokio --features rt-multi-thread,macros`. `topcoat::start` binds `HOST`/`PORT`, defaulting to `127.0.0.1:3000`. **[verified]** `docs/manual_setup.md`; `crates/topcoat/src/serve.rs` lines 55-72.

**Routing.** **[verified]** `docs/router.md`, `docs/router/module.md`, `docs/router/route.md`.

- `module_router!()` derives URLs from the Rust module tree (`app::about` serves `/about`); no filesystem scan, discovery is link-time via `inventory`.
- Or explicit paths: `#[page("/")]`, `#[route(GET "/api/health")]`, registered with `Router::builder().page(f).route(g)` or collected with `.discover()`.
- `#[layout]` wraps pages; `#[layer]` is middleware (`next.run(cx, body).await`).
- `href!(handler, param: value)` generates URLs from handler names.

**Handlers and extraction.** Every handler takes `cx: &Cx` first, then at most one body extractor implementing `FromRequest` (`Json<T>`, `Form<T>`, `Bytes`, `Multipart`, `WebSocketUpgrade`). There are no axum-style multi-extractor signatures; path params, query, headers and shared state are all read through functions on `cx` (`path_param!`, `query_params::<Q>(cx)`, `headers(cx)`, `context::<T>(cx)`). Routes return `Result<T>` where `T: AsyncIntoResponse` (strings, `Json<T>`, status/header tuples). **[verified]** `docs/router/route.md`; `docs/router/content.md`; `llms.txt` lines 36-46.

**State.** `Cx` is a typed map. Share a value across requests with `.with(value)` on the router builder (must be `Send + Sync + 'static`, `Clone` not required); read it with `context::<T>(cx)`, which panics if absent, or `try_context::<T>(cx)`. **[verified]** `docs/context.md`, "Sharing values across requests".

```rust
struct PageViews(AtomicU64);

let router = module_router!().with(PageViews(AtomicU64::new(0))).build();

fn count_view(cx: &Cx) -> u64 {
    context::<PageViews>(cx).0.fetch_add(1, Ordering::Relaxed) + 1
}
```

Full runnable version: `examples/context/src/main.rs`.

**Forms.** Plain HTML forms posting to `#[route(POST)]` handlers that take `Form(input): Form<T>` and return `see_other(href!(page).resolve(cx))` (POST/redirect/GET). A form submission reloads the whole document (issue #541). Validation is on the roadmap, not shipped. **[verified]** `examples/toasty-todo/src/main.rs` and `src/todos.rs`; `README.md` roadmap.

**Static assets.** `asset!("./file.png")` declares a file; a bundler scans the compiled binary, copies files to an `assets/` directory beside the executable with content-hashed names, and `.assets(AssetBundle::load()?)` serves them under `/_topcoat/assets`. The `fs` feature adds `.public_dir("./public")` for un-hashed files. **[verified]** `docs/asset.md`; `llms.txt` line 102.

**Gotcha found by the probe.** `#[shard]` and `#[component]` functions define an item with the function's name, so a local variable of the same name fails to compile (`let board = ...` inside a file with `#[shard] async fn board`): "`board` is interpreted as a constant, not a new binding". **[verified]** probe build error.

## 3. Live updates

This is Topcoat's strongest fit for the board. **[verified]** by docs and by probe.

**What it provides.**

| Mechanism | What it is | Source |
| --- | --- | --- |
| `live!` / `emit!` | A region whose body is ordinary async Rust; each `emit!` replaces the region's HTML in the browser. Over plain HTTP it streams during the response (suspense, progress). | `docs/view/live.md` |
| `connected(cx)` | Called inside a page or shard, makes the browser open a WebSocket after the HTTP response and re-run that page or shard on it; the body can then wait indefinitely and emit on every change. Added in 0.9.0. | `docs/view/live.md`, "Long-lived Connections"; `crates/topcoat/CHANGELOG.md` 0.9.0 (#443, #445) |
| `#[shard]` | A component with its own endpoint that the browser can re-render independently; scopes a connected render to part of the page. | `docs/runtime/shard.md` |
| Signals and tracked reads | Browser state; changing a signal the server read re-renders the page or shard (browser-initiated, not server push). | `docs/runtime.md` |
| `#[procedure]` | Server function callable from a browser event handler. | `docs/runtime/procedure.md` |
| SSE (`sse` feature) | `Sse::new(stream)` response with keep-alive and `Last-Event-ID`; you write the client JS. | `docs/router/content/sse.md`; `examples/sse` |
| WebSocket (`websocket` feature) | Raw `WebSocketUpgrade` routes. | `docs/router/content/websocket.md` |
| htmx, Alpine AJAX, Datastar | Header/fragment helpers; Datastar `PatchElements` over SSE. Each library's script is loaded separately. | `docs/htmx.md`, `docs/alpine_ajax.md`, `docs/datastar.md` |

**The pattern for a board** is the documented chat example (`examples/live/src/chat.rs`): shared state holds a `tokio::sync::broadcast::Sender<()>`; the live body subscribes, emits, and loops on `recv()`. Subscribe before reading state so no change is missed. The repo's admin demo uses the same shape for dashboard cards (`demos/admin/src/app/_admin/_dashboard.rs`).

Probe version, which ran as written against 0.12.1:

```rust
#[shard]
async fn task_board(cx: &Cx) -> Result<impl View> {
    Ok(live! {
        let board = context::<Board>(cx);          // shared via .with(Board { .. })
        let mut changed = board.subscribe();       // broadcast::Receiver<()>
        loop {
            let token = emit! {
                <ul id="tasks" data-testid="tasks">
                    for task in board.tasks() {
                        <li id=(format!("task-{}", task.id)) data-testid="task" data-stage=(task.stage.clone())>
                            (task.title.clone())
                        </li>
                    }
                </ul>
            }?;
            if !connected(cx) {
                break Ok(token);                   // HTTP render: emit once and finish
            }
            changed.recv().await.ok();             // connected render: wait for a change
        }
    })
}
```

Router setup it needs: `.discover()` (registers the shard endpoint), `.assets(AssetBundle::load()?)` (serves the runtime script), `.layer(RuntimeLayer::new())` added after application layers, and `topcoat::runtime::script()` in `<head>`. **[verified]** `docs/runtime.md`, "Setup"; `examples/live/src/main.rs`.

**What the probe observed.** **[verified]**

- The first HTTP response already contains the full current list, with the shard delimited by HTML comments: `<!--::topcoat::shard::start(...)--><!--::topcoat::connect--><ul id="tasks" ...>...</ul><!--::topcoat::shard::end(...)-->`.
- With JavaScript disabled the page still shows current state; it just never updates.
- With JavaScript on, the browser opens one WebSocket to the page's own URL (`ws://127.0.0.1:<port>/`, subprotocol `topcoat-runtime`) and sends a JSON render request for the shard. The server answers with a `snapshot` frame, then one `swap` frame per `emit!`, each carrying the region's complete HTML: `{"run":1,"frame":{"t":"swap","region":"c5f0...","html":"<ul ...>...</ul>"}}`.
- A `POST /api/tasks` from Node's `fetch` changed the open page 9 ms later. Author-supplied `id` and `data-*` attributes survive swaps unchanged.

**Semantics to design around.** **[verified]** `docs/view/live.md` unless noted.

- Updates are whole-region HTML replacement, morphed into the DOM ("elements are matched by position and tag, or by `id` when present"; `docs/runtime/shard.md`). There is no fine-grained diff on the wire, and frames are uncompressed (#635). Irrelevant on localhost at board scale. **[inferred]** for the scale judgement.
- Region granularity is the author's choice: one live region for the board, or one per column or card. Live regions inside a `view!` loop need `#[key(item.id)]`.
- One WebSocket per tab carries all connected renders; default cap 64 concurrent renders per connection (`RuntimeLayer::max_runs_per_connection`), excess get 429. A per-card live region design with more than 64 cards would hit this; a per-board or per-column region will not. **[inferred]** for the design consequence.
- On disconnect the browser reconnects with exponential backoff from 1 s up to 30 s (`crates/topcoat-runtime/browser/src/render/connection.ts` lines 53-54, 184-190) and the live body restarts from the top, so it must re-read current state on every run. After a Coordinator restart a tab may show stale state for up to 30 s. **[inferred]** for the restart consequence.
- There is no connection-state signal or attribute. Probe: after the server was killed the page kept showing the last state and nothing on `<html>` changed. Issue #637 describes a user wrapping `window.WebSocket` to show a "reconnecting" banner.
- A WebSocket to the page URL is subject to the default origin policy (same-origin only). **[verified]** `crates/topcoat-router/src/origin.rs` lines 140-150.
- `connected(cx)` "does not finish the HTTP response or stop an await. Only wait indefinitely after it returns `true`."

**Not provided.** LiveView-style minimal diffs; server-initiated updates without the runtime script; any built-in bridge from a database to a change notification (you bring the channel). **[not found]** in docs or source.

## 4. Relationship to axum, tower, hyper and tokio

**Built on hyper and tokio directly; not on axum.** `topcoat-router` depends on `hyper` (server, http1, http2), `hyper-util`, `http`, `http-body`, `matchit` for path matching, `tokio`, and `tokio-tungstenite` for WebSockets. `tower` and `tower-http` appear only for the optional `compression` and `tower` features. axum is not a dependency. **[verified]** `crates/topcoat-router/Cargo.toml`; probe `Cargo.lock` (hyper 1.13.1, tokio 1.55.0, matchit 0.9.2, no axum).

**It is a sibling of axum, with its own handler model.** The announcement says: "Topcoat and Axum cover very different use cases. In fact, I expect many Topcoat users will end up using Axum as well within their projects. Axum is a lower-level HTTP router that makes it easy to build HTTP API endpoints." **[verified]** `https://tokio.rs/blog/2026-07-22-announcing-topcoat`, "What about Axum".

**Composable through the `tower` feature (not default).** **[verified]** `docs/router/tower.md`.

- `TowerRoute::any("/legacy/{*rest}", axum_router)` mounts a tower service (for example an `axum::Router`) inside a Topcoat router.
- `TowerLayer::new(layer)` runs tower middleware around Topcoat handling (one inner call per request, so no retry middleware).
- `TowerService::new(topcoat_router)` exposes a Topcoat router as a tower service, for example `axum::Router::new().route("/api/health", ...).fallback_service(TowerService::new(topcoat))`. Forward the full path; stripping a prefix breaks generated links.

**A JSON API can live beside pages in one server, three ways.**

1. Natively, in the same Topcoat router: `#[route(POST "/api/tasks")] async fn f(cx: &Cx, Json(input): Json<T>) -> Result<Json<U>>`. **[verified]** `docs/router/route.md`; probe (GET and POST JSON routes beside the page, same process, same shared state). Non-browser clients pass the default origin policy: "The request had neither an `origin` nor a `sec-fetch-site` header. We assume it comes from a non-browser client and allow the request." (`crates/topcoat-router/src/origin.rs` lines 189-191; probe POSTs returned 200.) An `openapi` feature can document such routes (`docs/openapi.md`, added in 0.12.1).
2. axum owns the listener and the API; Topcoat is the fallback service. **[verified]** as documented; not run in the probe.
3. Topcoat owns the listener; an axum router is mounted under `/api/{*rest}`. **[verified]** as documented; not run in the probe.

**Custom listeners.** `topcoat::serve(listener, router)` and `serve_until(listener, router, signal)` accept any `Listener` (implemented for `TcpListener` and `UnixListener`); `Router::handle(request)` dispatches one `http::Request` with no server at all. **[verified]** `crates/topcoat/src/serve.rs`; `crates/topcoat-router/src/listener.rs`; `crates/topcoat-router/src/router.rs` line 74.

## 5. sqlx

**No integration, no examples, no mention.** `grep -ri sqlx` over the repository at `v0.12.1` matches only `Cargo.lock`, where `sqlx-core` and `sqlx-mysql` appear as transitive dependencies of Toasty's MySQL driver (`toasty-driver-mysql`). No Topcoat crate, guide or example uses sqlx. **[not found]**

**The blessed database layer is Toasty**, the tokio team's ORM. `topcoat new --database` offers only `toasty` or `none`; the todo example and admin demo use Toasty with SQLite; "Better Toasty integration" is on the roadmap. **[verified]** `docs/cli/new.md`; `examples/toasty-todo`; `demos/admin/Cargo.toml`; `README.md` roadmap. Nothing in Topcoat requires Toasty; it is stored in context like any other value (`module_router!().with(db)`).

**sqlx works without friction.** **[verified]** by probe with `sqlx` 0.9.1 (`sqlite`, `runtime-tokio`, `macros`):

- `module_router!().with(pool)` then `context::<SqlitePool>(cx)` returns `&SqlitePool`, which is directly usable as an executor.
- `sqlx::query!(...)` (compile-time checked, `DATABASE_URL` set at build) compiles and runs inside a `live!` body in a `#[shard]`.
- `?` on `sqlx::Error` works because `topcoat::Error` implements `From<E>` for any `E: std::error::Error + Send + Sync + 'static` (`crates/topcoat-core/src/error.rs` lines 280-290).
- A Playwright run showed the sqlx-backed live list growing after a row was inserted and the broadcast channel fired.

**Friction to expect.**

- SQLite has no change notification, so the Coordinator must fire an in-process channel after each committed write; Topcoat only reacts to that channel. **[inferred]**
- `topcoat dev` and `topcoat asset bundle` invoke `cargo build`, so sqlx's compile-time checking needs `DATABASE_URL` in their environment or committed `.sqlx` offline data. **[inferred]**; the probe passed `DATABASE_URL` to `topcoat asset bundle` and it built.
- A failing query surfaces as a 500 with nothing logged (#584) unless the application logs it itself (an `error_boundary`, a `#[layer]`, or mapping errors before `?`). **[verified]** for the missing logging; the workarounds are **[inferred]**.

## 6. Testing

**Built-in test utilities: none.** Issue #167 "Figure out testing story" ("How does one write tests for the UI that go through the full stack?") is open with no replies. The repository contains no Playwright, WebDriver or headless-browser tests; the browser runtime is unit-tested with vitest and happy-dom, and Rust code with ordinary `#[test]`s. **[verified]** issues API; repository search; `crates/topcoat-runtime/browser/package.json`.

**What exists for in-process tests.** **[verified]** by source and probe.

- `Router::handle(request).await` returns an `http::Response` without a socket; `topcoat::router::to_bytes(body, limit)` collects the body. The probe's JSON route test:

  ```rust
  let router = builder(pool).build();
  let request = Request::builder()
      .method(Method::POST).uri("/api/tasks")
      .header("content-type", "application/json")
      .body(Body::from(r#"{"id":7,"title":"t","stage":"queued"}"#)).unwrap();
  let response = router.handle(request).await;
  assert_eq!(response.status(), StatusCode::OK);
  ```

- Components render to a string without a router: `Cx::new().with(value)` then `view.single().await?.render(cx)` (`examples/routerless/src/main.rs`; `docs/context.md`: "For tests, start with an empty `Cx::new()`"). `.single()` panics on live views; `.first()` keeps only the first emission (`llms.txt` line 55).
- Pages that render `topcoat::runtime::script()` or any `asset!` need an asset bundle even in tests. Without `.assets(...)` the probe's page test panicked ("attempted to access the asset config, but none was registered") and returned 500. `AssetBundle::load()` looks beside `current_exe()` (`crates/topcoat-asset/src/bundle.rs` lines 29-45), which for a test binary is not where the app's bundle is; `AssetBundle::load_dir(<target>/debug/assets)` pointing at the main binary's bundle worked in the probe. The docs warn against reusing a bundle across builds (`docs/asset.md`: "Do not reuse a bundle from another build"), so treat that as fragile. **[verified]** probe; the fragility judgement is **[inferred]**.

**What a Playwright test needs.**

1. *A bundle.* Run `topcoat asset bundle` (it builds the binary, then writes `target/<profile>/assets/`) before starting the server; otherwise `AssetBundle::load()` fails at startup with "no asset bundle at .../assets". In 0.12.1 the command accepts only `--bin`, `--package`, `--release`, `--profile`, `--out` (no `--features`; #639). **[verified]** probe; `topcoat asset bundle --help`.
2. *An ephemeral port.* Bind your own listener and pass it to `topcoat::serve`. **[verified]** probe:

   ```rust
   let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
   println!("LISTENING http://{}", listener.local_addr().unwrap());
   topcoat::serve(listener, router).await.unwrap();
   ```

   The alternative is `topcoat::start` with a `PORT` environment variable chosen by the test harness. Note `topcoat dev` passes `HOST`/`PORT` to the app (`crates/topcoat-cli/src/dev/app_server.rs` lines 25-27), so a binary that binds its own listener should still honour `PORT` when set. `serve` shuts down gracefully on SIGTERM; `serve_until` takes a custom shutdown future.
3. *JavaScript on, for live behaviour.* The initial render needs no JS; updates need the runtime script and its WebSocket. **[verified]** probe.
4. *A readiness signal for the live connection.* A state change made before the tab's connected render has subscribed is still shown (the connected render re-reads state), but a test that asserts "an update arrived" should wait for the socket first. The probe used `page.waitForEvent("websocket")`. **[verified]** probe.
5. *Selectors.* Use your own `id` and `data-testid` attributes; they are emitted verbatim and survive swaps. Do not select on Topcoat's generated identifiers: region ids are hashes of identity and source location, and a shard's generated endpoint path (`/_topcoat/runtime/shards/<hash>`) "changes when the shard is renamed or moved"; it differed between two builds of the probe after code above the shard was edited. `#[shard("/board/tasks")]` pins an endpoint path if one is ever needed. **[verified]** probe; `docs/runtime/shard.md`, "Path"; `crates/topcoat-view/src/region.rs`.

Sketch of the test the probe ran, rewritten as strict TypeScript for `@playwright/test`. The Playwright calls are the ones the probe exercised with `playwright-core` 1.66.1; the fixture wiring was not run in this form. **[inferred]** for the fixture shape.

```ts
import { test as base, expect } from "@playwright/test";
import { spawn, type ChildProcess } from "node:child_process";
import { createInterface } from "node:readline";

type Coordinator = { baseUrl: string };

const test = base.extend<{ coordinator: Coordinator }>({
  coordinator: async ({}, use) => {
    const child: ChildProcess = spawn(process.env["COORDINATOR_BIN"] ?? "", [], {
      stdio: ["ignore", "pipe", "inherit"],
    });
    const baseUrl = await new Promise<string>((resolve, reject) => {
      if (child.stdout === null) return reject(new Error("no stdout"));
      createInterface({ input: child.stdout }).on("line", (line: string) => {
        const match = /^LISTENING (\S+)/.exec(line);
        if (match?.[1] !== undefined) resolve(match[1]);
      });
      child.once("exit", (code) => reject(new Error(`server exited: ${String(code)}`)));
    });
    await use({ baseUrl });
    child.kill("SIGTERM");
  },
});

test("board shows a task that appears after load", async ({ page, coordinator }) => {
  const socket = page.waitForEvent("websocket");
  await page.goto(coordinator.baseUrl);
  await socket;

  const response = await fetch(`${coordinator.baseUrl}/api/tasks`, {
    method: "POST",
    headers: { "content-type": "application/json" },
    body: JSON.stringify({ id: 2, title: "second", stage: "running" }),
  });
  expect(response.status).toBe(200);

  await expect(page.locator('#task-2[data-stage="running"]')).toBeVisible();
});
```

Playwright's own `webServer` config option wants a URL known in advance, so it pairs with a fixed `PORT`, not with an ephemeral one; a per-worker fixture like the above gives each worker its own server and database. **[inferred]** (Playwright's docs were not re-read for this ticket.)

## 7. Client-side story

- **No Node toolchain, bundler or WASM for the application.** The browser runtime is a prebuilt 48.6 kB ES module shipped inside the `topcoat-runtime` crate (`crates/topcoat-runtime/browser/dist/index.js`, declared as `pub const SCRIPT: Asset = asset!("browser/dist/index.js", rename: "topcoat")` in `crates/topcoat-runtime/src/lib.rs` line 46) and copied into the asset bundle by the `topcoat` CLI. Node, TypeScript, tsup and vitest are used only to develop Topcoat itself. **[verified]** source; probe bundle contained exactly `manifest.toml` and `topcoat-<hash>.js`.
- **Generated JavaScript.** `$(...)` runtime expressions and `@event` handlers are translated to JavaScript source by the `view!` macro at compile time, embedded in `data-topcoat-*` attributes and marker comments, and compiled in the browser with `new Function`. A board that only displays server state needs none of this; `live!` plus `connected` uses the runtime script but no generated expressions. **[verified]** `docs/runtime.md`; issue #484; probe HTML contained no expression attributes.
- **No TypeScript is generated or required.** **[verified]** by absence in docs and probe output.
- **Adding custom client JS.** A file through the asset pipeline, `<script src=(asset!("./feed.js"))></script>` (`examples/sse/src/main.rs`); an inline handler as a JS string, `@click="alert('hi')"`; or `raw!("...js...", rust_fallback)` inside an expression (`docs/runtime.md`; `llms.txt` line 80). Elements that a custom script adds are removed by the next rerun of the enclosing page or shard (#540).
- **CSS.** Plain stylesheets via `asset!`, or the `tailwind` feature, which downloads the standalone Tailwind CLI at build time ("Tailwind CSS without Node"; `README.md`; `docs/tailwind.md`). The optional Topcoat UI component library requires Tailwind and Iconify (`docs/cli/new.md`).
- **The Playwright suite is therefore the only Node/TypeScript project in the repo**, independent of the Rust build. **[inferred]**

## 8. Fit for a live local board

**In favour.** **[verified]** facts, **[inferred]** judgement.

- The exact feature needed (server-pushed re-render on a server-side event) is built in, documented, demonstrated in two first-party examples, and worked first time in the probe.
- Server rendering with direct database access matches a single-process, single-user service: no API layer between board and store, no client state to synchronise.
- JSON routes for the CLI live in the same router and share the same context values.
- No JavaScript to write and no Node build for the app.

**Against, or at least to plan for.**

1. **Churn.** Pre-1.0, "expect breaking changes", twelve minor releases in four months, a breaking 0.13.0 queued. Budget for migrations and pin the version exactly (`topcoat = "=0.12.1"`), with `topcoat-cli` pinned to the same version. **[verified]** facts; **[inferred]** advice.
2. **MSRV tracks new stable closely** (1.99; local toolchain is 1.100.1, so fine today). **[verified]**
3. **The asset bundle is mandatory and lives beside the binary.** `cargo run` alone fails at startup once the runtime script is used; dev needs `topcoat dev`, CI and tests need `topcoat asset bundle`, and a distributable is a binary plus a directory from the same build (#638). For a local single-user tool that is installed rather than run from the repo, this affects packaging. **[verified]** probe; #638.
4. **No testing story** (#167); the approach in section 6 works but is self-made. **[verified]**
5. **Silent failure modes.** Handler errors are not logged (#584); a disconnected board shows stale data with no indicator (#637) and may take up to 30 s to reconnect after a Coordinator restart. A board whose job is to show live Worker state should not look live when it is not, so plan a small custom indicator. **[verified]** facts; **[inferred]** advice.
6. **Macro-heavy code**: slower incremental builds and weak IDE support inside `view!` (#486), plus a second formatter (`topcoat fmt`) alongside `cargo fmt`. **[verified]** as reported by users and docs; not measured here beyond a 2 s incremental build of the tiny probe.
7. **One Topcoat app per Cargo target directory** (#517). Fine for one server binary in the workspace. **[verified]** as reported.

None of these is specific to "live"; the live path itself showed no problem at probe scale.

**Fallbacks inside the same ecosystem**, in increasing distance from Topcoat. **[verified]** that each exists; **[inferred]** as recommendations.

1. *Topcoat pages without its runtime*: the `sse` feature with a small hand-written `EventSource` script (`examples/sse`), or the `datastar`/`htmx` integrations. Keeps the user's constraint; trades the built-in WebSocket morphing for a third-party or hand-rolled client script. Still needs the asset bundle if scripts go through `asset!`.
2. *axum for the API, Topcoat for pages*, joined with `TowerService` or `TowerRoute`. If Topcoat later has to go, the API and CLI are untouched.
3. *Plain axum + SSE* (axum's `Sse` response) with any HTML templating crate. Outside the "use topcoat" constraint; listed only because the ticket asks what the fallback would be.

## Implications for the design

**How the board is built.**

- Build it as a Topcoat page whose board (or each column) is a `#[shard]` containing a `live!` region that loops on a change channel and calls `connected(cx)`. No custom JavaScript is needed for live state.
- The Coordinator needs one in-process change signal (for example a `tokio::sync::broadcast::Sender<()>` or a `watch` channel carrying a revision number) that every state-changing code path fires after commit, shared with the router via `.with(...)`. With SQLite there is no other source of change events. If anything outside the Coordinator process ever writes the database, the board will not see it.
- Each emission re-queries and re-renders the region. Subscribe before querying. Keep region count per page well under 64.
- Give every card a stable `id` (for morphing) and `data-testid` plus `data-*` state attributes such as stage and recommendation (for Playwright).
- Add an explicit "connection lost" affordance; Topcoat does not provide one.
- Log handler errors yourself.

**How the workspace is laid out.**

- Topcoat must be linked into the server binary: discovery is link-time and the bundler scans the built executable. A library crate holding pages is possible **[inferred]**, but the crate that produces the Coordinator binary is the one `topcoat dev -p <pkg>` and `topcoat asset bundle -p <pkg>` target.
- The JSON API can be Topcoat `#[route]`s in the same router (one framework, one state mechanism, verified working) or an axum router composed through the `tower` feature (insulates the API from Topcoat churn at the price of two handler styles). This is the main open design choice Topcoat leaves.
- The CLI crate should not depend on `topcoat`; share request/response types through a small plain crate. **[inferred]**
- Keep domain logic and sqlx queries in a crate with no Topcoat dependency so that Topcoat upgrades touch only the web layer. **[inferred]**
- Only one Topcoat binary per target directory (#517).
- Tooling to pin: `topcoat-cli` at the same version as `topcoat`; `DATABASE_URL` or `.sqlx` offline data available to `topcoat dev` and `topcoat asset bundle`.
- Have the server honour `PORT` (and print its bound address) so both `topcoat dev` and tests can drive it; a fixed default port lets open board tabs reconnect after a restart, an ephemeral one does not.

**How web tests run.**

- Playwright in its own strict-TypeScript Node project. Before the suite: `topcoat asset bundle -p <server>`, then start the built binary per worker on an ephemeral port with a fresh SQLite file, read the address from stdout, and drive state through the same JSON API the CLI uses.
- Wait for the page's WebSocket before asserting on pushed updates; assert on `data-*` attributes.
- Cover handlers and JSON routes in Rust with `Router::handle`; cover pure rendering with `Cx::new()` and `.single()`/`.first()`. Expect to maintain these helpers yourself.

## Open questions research could not settle

1. **When 0.13.0 ships and how much it breaks.** The release PR has been open since 2026-11-10; `main` already contains a redesigned view layer. Whether to start on 0.12.1 or wait is a judgement call. No published roadmap dates were found.
2. **Whether Topcoat will ship a test harness** (#167 has no discussion), a connection-state signal (#637), embedded assets (#638) or error logging (PR #633 unmerged). All are open.
3. **MSRV policy.** No written policy was found; the observed behaviour is "recent stable".
4. **Behaviour at board scale under real load**: many regions, large regions, rapid bursts of changes (does a slow tab lag the `broadcast` channel, and is a lagged `recv()` error handled sensibly by the `.ok()` idiom?). The probe used one small region and single changes. A `watch` channel would coalesce bursts; not tested.
5. **Topcoat pages living in a library crate** of a workspace, with the binary in another crate: expected to work through link-time discovery, not tried.
6. **axum composition in practice** (`TowerService` fallback or `TowerRoute` mount) with the runtime WebSocket passing through axum: documented, not run.
7. **Reconnection after a Coordinator restart** on a fixed port: source says backoff up to 30 s and a fresh render; not timed in the probe.
8. **Single-binary distribution.** Whether the user needs the Coordinator installable as one file decides how much issue #638 matters; that is a product question, not a research one.
9. **Whether "Topcoat" for the API too is what the user meant by "for any web stuff".** The framework supports either reading.
