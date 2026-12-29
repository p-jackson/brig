//! Throwaway host listener for the wire protocol trial.
//! Speaks HTTP/1.1 and cleartext HTTP/2 (prior knowledge) on each port given, and logs every request.

use std::collections::HashMap;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use axum::Router;
use axum::body::{Body, Bytes};
use axum::extract::{DefaultBodyLimit, Query};
use axum::http::{HeaderMap, Method, Uri, Version};
use axum::response::Response;
use axum::routing::{any, get};
use sha2::{Digest, Sha256};

fn now() -> String {
    let d = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
    format!("{}.{:03}", d.as_secs(), d.subsec_millis())
}

fn log(line: &str) {
    println!("{} {line}", now());
}

fn header_dump(headers: &HeaderMap) -> String {
    headers
        .iter()
        .map(|(k, v)| format!("{k}: {}", String::from_utf8_lossy(v.as_bytes())))
        .collect::<Vec<_>>()
        .join(" | ")
}

/// Logs when a handler or a response stream is dropped before it finished,
/// which is how the listener sees a client that went away.
struct Guard {
    label: String,
    done: bool,
}

impl Drop for Guard {
    fn drop(&mut self) {
        if !self.done {
            log(&format!("DROPPED before completion: {}", self.label));
        }
    }
}

async fn echo(method: Method, version: Version, uri: Uri, headers: HeaderMap, body: Bytes) -> Response {
    let hash = format!("{:x}", Sha256::digest(&body));
    log(&format!(
        "echo {method} {uri} {version:?} len={} sha256={hash} [{}]",
        body.len(),
        header_dump(&headers)
    ));
    let content_type = headers
        .get("content-type")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("application/octet-stream")
        .to_owned();
    let host = headers.get("host").and_then(|v| v.to_str().ok()).unwrap_or("-").to_owned();
    Response::builder()
        .header("content-type", content_type)
        .header("x-body-sha256", hash)
        .header("x-seen-host", host)
        .header("x-seen-version", format!("{version:?}"))
        .body(Body::from(body))
        .expect("static response parts")
}

async fn headers(method: Method, version: Version, uri: Uri, headers: HeaderMap) -> String {
    log(&format!("headers {method} {uri} {version:?} [{}]", header_dump(&headers)));
    let mut out = format!("{method} {uri} {version:?}\n");
    for (k, v) in &headers {
        out.push_str(&format!("{k}: {}\n", String::from_utf8_lossy(v.as_bytes())));
    }
    out
}

async fn hold(version: Version, uri: Uri, headers: HeaderMap, Query(q): Query<HashMap<String, String>>) -> String {
    let secs: u64 = q.get("secs").and_then(|s| s.parse().ok()).unwrap_or(30);
    let host = headers.get("host").and_then(|v| v.to_str().ok()).unwrap_or("-");
    let label = format!("hold {uri} {version:?} host={host}");
    log(&format!("START {label}"));
    let mut guard = Guard { label: label.clone(), done: false };
    tokio::time::sleep(Duration::from_secs(secs)).await;
    guard.done = true;
    log(&format!("ANSWER {label}"));
    format!("held {secs} answered_at={}\n", now())
}

async fn stream(version: Version, uri: Uri, headers: HeaderMap, Query(q): Query<HashMap<String, String>>) -> Response {
    let every: u64 = q.get("every").and_then(|s| s.parse().ok()).unwrap_or(5);
    let count: u64 = q.get("count").and_then(|s| s.parse().ok()).unwrap_or(12);
    // Extra bytes per chunk, to tell a size-based proxy buffer from one that waits for the end.
    let pad: usize = q.get("pad").and_then(|s| s.parse().ok()).unwrap_or(0);
    let host = headers.get("host").and_then(|v| v.to_str().ok()).unwrap_or("-");
    let label = format!("stream {uri} {version:?} host={host}");
    log(&format!("START {label}"));
    let guard = Guard { label, done: false };
    let body = futures_util::stream::unfold((0u64, guard), move |(i, mut guard)| async move {
        if i >= count {
            guard.done = true;
            log(&format!("END {}", guard.label));
            return None;
        }
        if i > 0 {
            tokio::time::sleep(Duration::from_secs(every)).await;
        }
        let line = format!("chunk {i} sent_at={} {}\n", now(), "x".repeat(pad));
        Some((Ok::<_, std::io::Error>(Bytes::from(line)), (i + 1, guard)))
    });
    Response::builder()
        .header("content-type", "text/plain")
        .body(Body::from_stream(body))
        .expect("static response parts")
}

#[tokio::main]
async fn main() {
    let ports: Vec<u16> = std::env::args().skip(1).filter_map(|a| a.parse().ok()).collect();
    assert!(!ports.is_empty(), "usage: trial-listener PORT...");
    let app = Router::new()
        .route("/echo", any(echo))
        .route("/headers", any(headers))
        .route("/hold", any(hold))
        .route("/stream", get(stream))
        .layer(DefaultBodyLimit::disable());
    let mut tasks = Vec::new();
    for port in ports {
        let listener = tokio::net::TcpListener::bind(("127.0.0.1", port)).await.expect("bind");
        log(&format!("listening on 127.0.0.1:{port}"));
        let app = app.clone();
        tasks.push(tokio::spawn(async move { axum::serve(listener, app).await }));
    }
    for t in tasks {
        let _ = t.await;
    }
}
