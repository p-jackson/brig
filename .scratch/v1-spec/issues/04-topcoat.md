# topcoat

Type: research
Status: resolved

## Question

What is topcoat (described as a new library from the tokio team), and what does it offer for a live board?

- What it is, where it lives, its version and maturity, licence and minimum Rust version.
- Its rendering model, and how a page updates when state changes on the server.
- How it relates to axum and the rest of the tokio stack, and how it sits alongside sqlx.
- How pages built with it are tested, and what a Playwright test against one would look like.
- Anything that would make it a poor fit for a board that shows live Worker state.

## Answer

Full findings: [../research/topcoat.md](../research/topcoat.md) (sources fetched 2026-12-27; claims tagged verified / inferred / not found).

- **Identity.** Topcoat is real and is the tokio team's: crate `topcoat`, repository `https://github.com/tokio-rs/topcoat`, owners Carl Lerche and Julien Scholz, announced on tokio.rs on 2026-07-22. Latest release 0.12.1 (2026-11-10), MIT, MSRV 1.99, edition 2024. Self-described "early-stage and experimental, expect breaking changes": twelve minor releases in four months, most with breaking changes, and a breaking 0.13.0 is queued on `main`.
- **Model.** A full-stack, server-rendered framework with its own router, HTML macro (`view!`), async components, asset pipeline and a small prebuilt browser runtime. No WASM, no Node toolchain, no client build. Handlers take `cx: &Cx` plus at most one body extractor; shared state goes on the router with `.with(value)` and is read with `context::<T>(cx)`.
- **Live updates.** Built in and the best fit of anything in the framework: a `#[shard]` containing a `live!` region loops on an in-process channel, calls `connected(cx)`, and each `emit!` pushes the region's new HTML to every open tab over a WebSocket, morphed into the DOM. A throwaway probe on 0.12.1 showed a JSON POST from a non-browser client updating an open page in about 10 ms, with no hand-written JavaScript. Initial HTML is complete without JS; updates need JS.
- **Tokio stack.** Built directly on hyper and tokio, not on axum. Composes with axum and tower through the optional `tower` feature in both directions. A JSON API can sit beside pages in one process either as native `#[route]` + `Json` handlers (verified) or as an axum router mounted alongside (documented).
- **sqlx.** No integration and no mention; Toasty is the blessed ORM. sqlx nevertheless works unmodified: a `SqlitePool` in context, `sqlx::query!` inside a live region, and `?` on `sqlx::Error` all compiled and ran in the probe. SQLite gives no change events, so the Coordinator must fire the change channel itself after each write.
- **Testing.** No test utilities; upstream issue #167 "Figure out testing story" is open and empty. In-process tests use `Router::handle(request)`. Playwright works: bind `127.0.0.1:0`, pass the listener to `topcoat::serve`, print the address, wait for the page's WebSocket, assert on your own `id` / `data-*` attributes (they survive swaps).
- **Poor-fit risks.** API churn; a mandatory asset-bundle directory beside the binary, so the `topcoat` CLI is needed in dev, CI and packaging (`cargo run` alone fails once the runtime script is used); handler errors are not logged; a disconnected page shows stale state with no indicator and reconnects with backoff up to 30 s; macro-heavy code with slow builds and weak IDE support. None is specific to live boards; the live path itself showed no problem at probe scale.
- **Fallbacks, nearest first.** Topcoat pages with its `sse` feature or the Datastar/htmx integrations; axum for the API with Topcoat for pages; plain axum + SSE.
- **Left open.** Whether the JSON API should be Topcoat routes or axum; whether to start on 0.12.1 or wait for 0.13; whether single-binary distribution matters (it conflicts with the asset bundle today).
