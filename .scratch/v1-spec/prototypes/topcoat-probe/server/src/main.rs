//! Probe server. Everything Topcoat-specific about pages lives in `board`.
//!
//! Environment:
//!   PORT               Topcoat TCP port (default 47801), always on 127.0.0.1
//!   PROBE_CSP          overrides the Content-Security-Policy value; "off" sends none
//!   PROBE_CSP_VIA      "tower" (default) | "layerfn"
//!   PROBE_ASSETS_DIR   load the bundle from this directory (AssetBundle::load_dir)
//!   PROBE_EXTRACT_DIR  where an embedded bundle is written at start
//!   PROBE_PLAIN_PORT   also serve a plain hyper service on this TCP port ...
//!   PROBE_PLAIN_SOCK   ... and on this unix socket
//!   PROBE_HTTP1_ONLY   serve the Topcoat router through hyper's http1 builder only
//!   PROBE_SHUTDOWN_MS  RouterService::shutdown_timeout (default: Topcoat's 30 s)
//!   PROBE_LIST_ROUTES  print the routing table and exit

use std::{convert::Infallible, env, io, path::PathBuf, sync::OnceLock, time::Duration};

use board::BoardState;
use http::{HeaderValue, header::CONTENT_SECURITY_POLICY};
use http_body_util::Full;
use hyper::{body::Bytes, service::service_fn};
use hyper_util::{rt::TokioIo, server::graceful::GracefulShutdown};
use tokio::{
    io::{AsyncRead, AsyncWrite},
    net::{TcpListener, UnixListener},
    sync::watch,
};
use topcoat::{
    asset::{AssetBundle, RouterBuilderAssetExt},
    context::Cx,
    router::{
        Body, LayerFn, LayerFuture, Next, Router, RouterBuilderDiscoverExt, RouterService,
        response::IntoResponse,
        tower::TowerLayer,
    },
    runtime::RuntimeLayer,
};
use tower_http::set_header::SetResponseHeaderLayer;

const STRICT_CSP: &str = "default-src 'none'; script-src 'self'; style-src 'self'; \
    img-src 'self' https:; connect-src 'self'; form-action 'self'; base-uri 'none'; \
    frame-ancestors 'none'";

#[cfg(embedded_assets)]
mod embedded {
    include!(concat!(env!("OUT_DIR"), "/embedded.rs"));
}

/// Where the bundle comes from, in order: explicit directory, embedded copy
/// written out at start, the `assets` directory beside the executable.
fn bundle() -> io::Result<AssetBundle> {
    if let Ok(dir) = env::var("PROBE_ASSETS_DIR") {
        eprintln!("assets: load_dir({dir})");
        return AssetBundle::load_dir(dir);
    }
    #[cfg(embedded_assets)]
    {
        let dir = env::var_os("PROBE_EXTRACT_DIR").map_or_else(
            || env::temp_dir().join(format!("topcoat-probe-assets-{}", std::process::id())),
            PathBuf::from,
        );
        std::fs::create_dir_all(&dir)?;
        for (name, bytes) in embedded::FILES {
            std::fs::write(dir.join(name), bytes)?;
        }
        eprintln!("assets: {} embedded files written to {}", embedded::FILES.len(), dir.display());
        return AssetBundle::load_dir(dir);
    }
    #[allow(unreachable_code)]
    {
        eprintln!("assets: AssetBundle::load() beside the executable");
        AssetBundle::load()
    }
}

static CSP: OnceLock<Option<HeaderValue>> = OnceLock::new();

/// Topcoat's own means: a path-less layer, which wraps every request.
fn csp_layer<'a>(cx: &'a Cx, body: Body, next: Next<'a>) -> LayerFuture<'a> {
    Box::pin(async move {
        // A miss (404/405) or handler error arrives here as `Err`; with `?`
        // it would leave without the header, so render it here instead.
        let mut response = match next.run(cx, body).await {
            Ok(response) => response,
            Err(error) => error.into_response(cx)?,
        };
        if let Some(Some(value)) = CSP.get() {
            response.headers_mut().insert(CONTENT_SECURITY_POLICY, value.clone());
        }
        Ok(response)
    })
}

fn router() -> io::Result<Router> {
    let csp = match env::var("PROBE_CSP").as_deref() {
        Ok("off") => None,
        Ok(value) => Some(HeaderValue::from_str(value).expect("PROBE_CSP is a header value")),
        Err(_) => Some(HeaderValue::from_static(STRICT_CSP)),
    };
    CSP.set(csp.clone()).unwrap();
    let builder = Router::builder().discover().with(BoardState::new()).assets(bundle()?);
    let builder = match (csp, env::var("PROBE_CSP_VIA").as_deref()) {
        (None, _) => builder,
        (Some(_), Ok("layerfn")) => builder.layer(LayerFn::new(None::<&str>, csp_layer)),
        (Some(value), _) => builder.layer(TowerLayer::new(SetResponseHeaderLayer::overriding(
            CONTENT_SECURITY_POLICY,
            value,
        ))),
    };
    // Application layers first, the runtime layer last (docs/runtime.md).
    Ok(builder.layer(RuntimeLayer::new()).build())
}

/// The second, unrelated service: plain hyper HTTP/1.1, no Topcoat.
async fn plain_conn<S>(stream: S, graceful: &GracefulShutdown, label: &'static str)
where
    S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    let service = service_fn(move |_request| async move {
        Ok::<_, Infallible>(hyper::Response::new(Full::new(Bytes::from(format!("plain hyper via {label}\n")))))
    });
    let conn = hyper::server::conn::http1::Builder::new().serve_connection(TokioIo::new(stream), service);
    let conn = graceful.watch(conn);
    tokio::spawn(async move {
        let _ = conn.await;
    });
}

/// Resolves when the shared shutdown signal fires.
async fn stopped(mut stop: watch::Receiver<bool>) {
    let _ = stop.wait_for(|stop| *stop).await;
}

async fn plain_tcp(listener: TcpListener, stop: watch::Receiver<bool>) {
    let graceful = GracefulShutdown::new();
    let stop = stopped(stop);
    tokio::pin!(stop);
    loop {
        tokio::select! {
            Ok((stream, _)) = listener.accept() => plain_conn(stream, &graceful, "tcp").await,
            () = &mut stop => break,
        }
    }
    drop(listener);
    graceful.shutdown().await;
    eprintln!("stopped: plain tcp");
}

async fn plain_unix(listener: UnixListener, path: PathBuf, stop: watch::Receiver<bool>) {
    let graceful = GracefulShutdown::new();
    let stop = stopped(stop);
    tokio::pin!(stop);
    loop {
        tokio::select! {
            Ok((stream, _)) = listener.accept() => plain_conn(stream, &graceful, "unix").await,
            () = &mut stop => break,
        }
    }
    drop(listener);
    let _ = std::fs::remove_file(path);
    graceful.shutdown().await;
    eprintln!("stopped: plain unix");
}

/// HTTP/1.1 only: drive `RouterService` (a hyper `Service`) ourselves instead
/// of `topcoat::serve`, which uses hyper-util's auto (h1 + h2) builder.
/// hyper-util's `GracefulShutdown` does not accept an http1 connection with
/// upgrades, so each connection task watches the stop signal itself.
async fn serve_http1_only(listener: TcpListener, service: RouterService, stop: watch::Receiver<bool>) {
    let mut conns = tokio::task::JoinSet::new();
    let accept_stop = stopped(stop.clone());
    tokio::pin!(accept_stop);
    loop {
        tokio::select! {
            Ok((stream, _)) = listener.accept() => {
                let service = service.clone();
                let stop = stop.clone();
                conns.spawn(async move {
                    let conn = hyper::server::conn::http1::Builder::new()
                        .serve_connection(TokioIo::new(stream), service)
                        .with_upgrades();
                    tokio::pin!(conn);
                    tokio::select! {
                        _ = conn.as_mut() => {}
                        () = stopped(stop) => {
                            conn.as_mut().graceful_shutdown();
                            // Open WebSockets never finish on their own; cap the wait.
                            let _ = tokio::time::timeout(Duration::from_secs(2), conn).await;
                        }
                    }
                });
            }
            () = &mut accept_stop => break,
        }
    }
    drop(listener);
    while conns.join_next().await.is_some() {}
}

async fn shutdown_signal() {
    let mut term = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()).unwrap();
    tokio::select! {
        _ = tokio::signal::ctrl_c() => {}
        _ = term.recv() => {}
    }
}

#[tokio::main]
async fn main() -> io::Result<()> {
    let router = router()?;
    if env::var_os("PROBE_LIST_ROUTES").is_some() {
        let mut paths: Vec<String> = router.routes().map(|route| route.path().as_str().to_owned()).collect();
        paths.sort();
        println!("{}", paths.join("\n"));
        return Ok(());
    }

    // One signal for every listener.
    let (stop_tx, stop_rx) = watch::channel(false);
    tokio::spawn(async move {
        shutdown_signal().await;
        eprintln!("shutdown signal received");
        let _ = stop_tx.send(true);
    });

    let mut tasks = tokio::task::JoinSet::new();
    if let Ok(port) = env::var("PROBE_PLAIN_PORT") {
        let listener = TcpListener::bind(("127.0.0.1", port.parse::<u16>().unwrap())).await?;
        println!("PLAIN http://{}", listener.local_addr()?);
        tasks.spawn(plain_tcp(listener, stop_rx.clone()));
    }
    if let Ok(path) = env::var("PROBE_PLAIN_SOCK") {
        let _ = std::fs::remove_file(&path);
        let listener = UnixListener::bind(&path)?;
        println!("PLAIN unix:{path}");
        tasks.spawn(plain_unix(listener, PathBuf::from(path), stop_rx.clone()));
    }

    let port: u16 = env::var("PORT").ok().map_or(47801, |port| port.parse().unwrap());
    let listener = TcpListener::bind(("127.0.0.1", port)).await?;
    let mut service = RouterService::new(router);
    if let Ok(ms) = env::var("PROBE_SHUTDOWN_MS") {
        service = service.shutdown_timeout(Duration::from_millis(ms.parse().unwrap()));
    }
    println!("LISTENING http://{}", listener.local_addr()?);

    let started = std::time::Instant::now();
    if env::var_os("PROBE_HTTP1_ONLY").is_some() {
        eprintln!("topcoat router served by hyper http1 builder only");
        serve_http1_only(listener, service, stop_rx.clone()).await;
    } else {
        topcoat::serve_until(listener, service, stopped(stop_rx.clone())).await?;
    }
    eprintln!("stopped: topcoat");
    while tasks.join_next().await.is_some() {}
    eprintln!("all listeners stopped after {:?} uptime", started.elapsed());
    Ok(())
}
