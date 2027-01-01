use std::convert::Infallible;
use std::sync::Arc;

use brig_coordinator::{BoardListener, Stop};
use hyper::body::Incoming;
use hyper::http::uri::Authority;
use hyper::service::service_fn;
use hyper_util::rt::{TokioExecutor, TokioIo, TokioTimer};
use hyper_util::server::conn::auto;
use hyper_util::server::graceful::GracefulShutdown;
use tokio::task::JoinSet;
use topcoat::router::request::Request;
use topcoat::router::response::Response;
use topcoat::router::{
    Body, HeaderMap, HeaderName, HeaderValue, Method, Router, StatusCode, header,
};

const POLICY: HeaderValue = HeaderValue::from_static(
    "default-src 'none'; script-src 'self'; style-src 'self'; img-src 'self' https:; \
     connect-src 'self'; form-action 'self'; base-uri 'none'; frame-ancestors 'none'",
);

const OPENER_POLICY: HeaderName = HeaderName::from_static("cross-origin-opener-policy");

#[derive(Clone)]
pub struct Door {
    router: Router,
    origin: Arc<str>,
}

impl Door {
    pub fn new(router: Router, origin: &str) -> Self {
        Self {
            router,
            origin: origin.into(),
        }
    }

    pub async fn answer(&self, request: Request) -> Response {
        let mut response = if self.is_meant_for_the_board(&request) {
            self.router.handle(request).await
        } else {
            self.refusal()
        };
        let headers = response.headers_mut();
        headers.insert(header::CONTENT_SECURITY_POLICY, POLICY);
        headers.insert(OPENER_POLICY, HeaderValue::from_static("same-origin"));
        response
    }

    fn is_meant_for_the_board(&self, request: &Request) -> bool {
        let headers = request.headers();
        let host = self.origin.trim_start_matches("http://");
        let named = request.uri().authority().map(Authority::as_str);
        let only_reads = [Method::GET, Method::HEAD].contains(request.method())
            && !headers.contains_key(header::UPGRADE);
        let is_from_here = match headers.get(header::ORIGIN) {
            Some(_) => is_only_value(headers, &header::ORIGIN, &self.origin),
            None => only_reads,
        };
        is_from_here
            && is_only_value(headers, &header::HOST, host)
            && named.is_none_or(|named| named == host)
    }

    fn refusal(&self) -> Response {
        let words = format!("The board is at {} and answers nothing else.", self.origin);
        let mut response = Response::new(Body::from(words));
        *response.status_mut() = StatusCode::FORBIDDEN;
        let text = HeaderValue::from_static("text/plain; charset=utf-8");
        response.headers_mut().insert(header::CONTENT_TYPE, text);
        response
    }
}

fn is_only_value(headers: &HeaderMap, name: &HeaderName, expected: &str) -> bool {
    let mut values = headers.get_all(name).iter();
    values.next().is_some_and(|value| value == expected) && values.next().is_none()
}

pub async fn serve(door: Door, listener: BoardListener, mut stop: Stop) {
    let mut server = auto::Builder::new(TokioExecutor::new()).http1_only();
    server.http1().timer(TokioTimer::new());
    let graceful = GracefulShutdown::new();
    let mut connections = JoinSet::new();
    loop {
        let (stream, _) = tokio::select! {
            accepted = listener.accept() => accepted,
            Some(_) = connections.join_next() => continue,
            () = &mut stop => break,
        };
        let door = door.clone();
        let service = service_fn(move |request: Request<Incoming>| {
            let door = door.clone();
            async move { Ok::<_, Infallible>(door.answer(request.map(Body::new)).await) }
        });
        let connection = server
            .serve_connection_with_upgrades(TokioIo::new(stream), service)
            .into_owned();
        connections.spawn(graceful.watch(connection));
    }
    drop(listener);
    graceful.shutdown().await;
}
