//! Instrumentation for the trial, not something a real server needs:
//!
//! * `CountingIo` wraps each accepted socket and counts the bytes read off
//!   it (what hyper/h2 took from the kernel, frames and all). It also holds
//!   the connection-cap permit.
//! * `LogLayer` wraps each request body and counts the bytes the service
//!   polled out of it (what tonic's decoder actually pulled), then prints one
//!   line per request.
use std::future::Future;
use std::io;
use std::pin::Pin;
use std::sync::Arc;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::task::{Context, Poll, ready};
use std::time::Instant;

use bytes::Bytes;
use http::{Request, Response};
use http_body::{Body as HttpBody, Frame};
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::sync::OwnedSemaphorePermit;
use tonic::transport::server::Connected;
use tonic::{Status, body::Body};
use tower_layer::Layer;
use tower_service::Service;

static START: OnceLock<Instant> = OnceLock::new();
static NEXT_CONN: AtomicU64 = AtomicU64::new(1);

/// Seconds since the server started, to the millisecond.
pub fn now() -> String {
    format!("{:9.3}", START.get_or_init(Instant::now).elapsed().as_secs_f64())
}

#[derive(Clone)]
pub struct ConnMeta {
    pub listener: &'static str,
    pub id: u64,
    pub socket_read: Arc<AtomicU64>,
}

pub struct CountingIo<T> {
    inner: T,
    meta: ConnMeta,
    _permit: Option<OwnedSemaphorePermit>,
}

impl<T> CountingIo<T> {
    pub fn new(listener: &'static str, inner: T, permit: Option<OwnedSemaphorePermit>) -> Self {
        let meta =
            ConnMeta { listener, id: NEXT_CONN.fetch_add(1, Relaxed), socket_read: Default::default() };
        println!("{} [{listener} c{}] connection accepted", now(), meta.id);
        Self { inner, meta, _permit: permit }
    }
}

impl<T> Drop for CountingIo<T> {
    fn drop(&mut self) {
        println!(
            "{} [{} c{}] connection closed, socket_read={}",
            now(),
            self.meta.listener,
            self.meta.id,
            self.meta.socket_read.load(Relaxed)
        );
    }
}

impl<T> Connected for CountingIo<T> {
    type ConnectInfo = ConnMeta;

    fn connect_info(&self) -> ConnMeta {
        self.meta.clone()
    }
}

impl<T: AsyncRead + Unpin> AsyncRead for CountingIo<T> {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        let before = buf.filled().len();
        let result = ready!(Pin::new(&mut self.inner).poll_read(cx, buf));
        self.meta.socket_read.fetch_add((buf.filled().len() - before) as u64, Relaxed);
        Poll::Ready(result)
    }
}

impl<T: AsyncWrite + Unpin> AsyncWrite for CountingIo<T> {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        Pin::new(&mut self.inner).poll_write(cx, buf)
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.inner).poll_flush(cx)
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.inner).poll_shutdown(cx)
    }
}

struct CountingBody {
    inner: Body,
    polled: Arc<AtomicU64>,
}

impl HttpBody for CountingBody {
    type Data = Bytes;
    type Error = Status;

    fn poll_frame(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
    ) -> Poll<Option<Result<Frame<Bytes>, Status>>> {
        let frame = ready!(Pin::new(&mut self.inner).poll_frame(cx));
        if let Some(Ok(frame)) = &frame
            && let Some(data) = frame.data_ref()
        {
            self.polled.fetch_add(data.len() as u64, Relaxed);
        }
        Poll::Ready(frame)
    }
}

#[derive(Clone)]
pub struct LogLayer;

impl<S> Layer<S> for LogLayer {
    type Service = Logged<S>;

    fn layer(&self, inner: S) -> Self::Service {
        Logged { inner }
    }
}

#[derive(Clone)]
pub struct Logged<S> {
    inner: S,
}

impl<S, R> Service<Request<Body>> for Logged<S>
where
    S: Service<Request<Body>, Response = Response<R>>,
    S::Future: Send + 'static,
{
    type Response = Response<R>;
    type Error = S::Error;
    type Future = Pin<Box<dyn Future<Output = Result<Self::Response, Self::Error>> + Send>>;

    fn poll_ready(&mut self, cx: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
        self.inner.poll_ready(cx)
    }

    fn call(&mut self, request: Request<Body>) -> Self::Future {
        let started = Instant::now();
        let conn = request.extensions().get::<ConnMeta>().cloned();
        let head = format!(
            "{:?} {} content-type={:?} authorization={}",
            request.version(),
            request.uri().path(),
            request.headers().get("content-type").map(|v| v.to_str().unwrap_or("?")).unwrap_or("-"),
            if request.headers().contains_key("authorization") { "present" } else { "none" },
        );
        let polled = Arc::new(AtomicU64::new(0));
        let counter = polled.clone();
        let request = request.map(|inner| Body::new(CountingBody { inner, polled: counter }));
        let response = self.inner.call(request);
        Box::pin(async move {
            let response = response.await;
            let (listener, id, socket_read) = match &conn {
                Some(c) => (c.listener, c.id, c.socket_read.load(Relaxed)),
                None => ("?", 0, 0),
            };
            let outcome = match &response {
                Ok(r) => format!(
                    "http={} grpc-status={}",
                    r.status().as_u16(),
                    // Errors are answered headers-only; a success carries its
                    // status in the trailers, after this line is printed.
                    r.headers().get("grpc-status").map(|v| v.to_str().unwrap_or("?")).unwrap_or("(trailers)"),
                ),
                Err(_) => "service error".to_string(),
            };
            println!(
                "{} [{listener} c{id}] {head} -> {outcome} body_polled={} socket_read_so_far={socket_read} {:.1}ms",
                now(),
                polled.load(Relaxed),
                started.elapsed().as_secs_f64() * 1e3,
            );
            response
        })
    }
}
