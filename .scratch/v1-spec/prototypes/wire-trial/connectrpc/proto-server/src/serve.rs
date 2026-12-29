//! HTTP/1.1-only serving. connectrpc's built-in `Server` (feature `server`)
//! always accepts HTTP/2 with prior knowledge and has no switch to turn that
//! off, so this drives hyper's http1 connection builder directly. With this
//! file in place of the `server` feature, h2 is not even compiled in.
use std::{convert::Infallible, error::Error, future::Future, io, sync::Arc, time::Duration};

use hyper::{Request, Response, body::Incoming, service::service_fn};
use hyper_util::rt::{TokioIo, TokioTimer};
use tokio::{
    io::{AsyncRead, AsyncWrite},
    sync::Semaphore,
};

const MAX_CONNECTIONS: usize = 64;
const HEADER_READ_TIMEOUT: Duration = Duration::from_secs(10);

/// Accept connections from `accept` forever and serve each as HTTP/1.1.
pub async fn serve_h1<A, AFut, Io, H, HFut, B>(name: &'static str, mut accept: A, handler: H)
where
    A: FnMut() -> AFut,
    AFut: Future<Output = io::Result<Io>>,
    Io: AsyncRead + AsyncWrite + Unpin + Send + 'static,
    H: Fn(Request<Incoming>) -> HFut + Clone + Send + 'static,
    HFut: Future<Output = Result<Response<B>, Infallible>> + Send,
    B: http_body::Body + Send + 'static,
    B::Data: Send,
    B::Error: Into<Box<dyn Error + Send + Sync>>,
{
    let limit = Arc::new(Semaphore::new(MAX_CONNECTIONS));
    loop {
        let permit = limit.clone().acquire_owned().await.expect("semaphore open");
        let io = match accept().await {
            Ok(io) => io,
            Err(err) => {
                println!("{} accept-error listener={name} {err}", crate::log::now());
                tokio::time::sleep(Duration::from_millis(50)).await;
                continue;
            }
        };
        let handler = handler.clone();
        tokio::spawn(async move {
            let conn = hyper::server::conn::http1::Builder::new()
                .timer(TokioTimer::new())
                .header_read_timeout(HEADER_READ_TIMEOUT)
                .serve_connection(TokioIo::new(io), service_fn(handler));
            if let Err(err) = conn.await {
                println!("{} conn-error listener={name} {err}", crate::log::now());
            }
            drop(permit);
        });
    }
}
