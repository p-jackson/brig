//! Hand-written HTTP/1.1 transport for connectrpc's generated clients.
//!
//! connectrpc 0.10.0's own `HttpClient` has no forward-proxy support and no
//! HTTP/1.1 unix-socket mode, so this covers three routes with one
//! connection per request on hyper's low-level http1 client:
//!
//! * `Direct`: TCP to the URL's host:port, origin-form request target.
//! * `Proxy`:  TCP to a forward proxy, absolute-form request target
//!   (`POST http://host:port/path HTTP/1.1`). No CONNECT.
//! * `Unix`:   a unix socket, origin-form request target.
//!
//! It never reads proxy settings from the environment.
use std::{io, path::PathBuf};

use connectrpc::client::{BoxFuture, ClientBody, ClientTransport};
use http::{HeaderValue, Request, Response, header::HOST};
use hyper::body::Incoming;
use hyper_util::rt::TokioIo;
use tokio::{
    io::{AsyncRead, AsyncWrite},
    net::{TcpStream, UnixStream},
};

#[derive(Clone, Debug)]
pub enum Route {
    Direct,
    /// `host:port` of the forward proxy.
    Proxy(String),
    Unix(PathBuf),
}

#[derive(Clone, Debug)]
pub struct H1Transport(pub Route);

impl ClientTransport for H1Transport {
    type ResponseBody = Incoming;
    type Error = io::Error;

    fn send(
        &self,
        mut req: Request<ClientBody>,
    ) -> BoxFuture<'static, io::Result<Response<Incoming>>> {
        let route = self.0.clone();
        Box::pin(async move {
            let authority = req.uri().authority().cloned();
            let authority = authority.ok_or_else(|| io::Error::other("URL has no host"))?;
            // hyper's low-level client adds no Host header and sends the URI
            // exactly as given: absolute-form unless it is rewritten here.
            let host = HeaderValue::from_str(authority.as_str()).map_err(io::Error::other)?;
            req.headers_mut().insert(HOST, host);
            if !matches!(route, Route::Proxy(_)) {
                let path = req.uri().path_and_query().map_or("/", |p| p.as_str());
                *req.uri_mut() = path.parse().map_err(io::Error::other)?;
            }
            match route {
                Route::Direct => {
                    let port = authority.port_u16().unwrap_or(80);
                    round_trip(tcp(&format!("{}:{port}", authority.host())).await?, req).await
                }
                Route::Proxy(proxy) => round_trip(tcp(&proxy).await?, req).await,
                Route::Unix(path) => round_trip(UnixStream::connect(path).await?, req).await,
            }
        })
    }
}

async fn tcp(addr: &str) -> io::Result<TcpStream> {
    let stream = TcpStream::connect(addr).await?;
    stream.set_nodelay(true)?;
    Ok(stream)
}

async fn round_trip<S>(stream: S, req: Request<ClientBody>) -> io::Result<Response<Incoming>>
where
    S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    let (mut sender, connection) = hyper::client::conn::http1::handshake(TokioIo::new(stream))
        .await
        .map_err(io::Error::other)?;
    // The connection task lives until the response body has been read.
    tokio::spawn(connection);
    sender.send_request(req).await.map_err(io::Error::other)
}
