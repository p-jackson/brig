//! Route by request path between two services, without tonic's `router`
//! feature (and so without axum). Used for two things:
//!
//! * the host socket, which serves more than one generated service;
//! * a per-method decode cap: two instances of the same generated service
//!   with different `max_decoding_message_size`, split on the method path.
use std::convert::Infallible;
use std::future::Future;
use std::pin::Pin;
use std::task::{Context, Poll};

use http::{Request, Response};
use tonic::body::Body;
use tower_service::Service;

type BoxFuture<R> = Pin<Box<dyn Future<Output = Result<Response<R>, Infallible>> + Send>>;

#[derive(Clone)]
pub struct Split<A, B> {
    pub takes: fn(&str) -> bool,
    pub first: A,
    pub second: B,
}

impl<A, B, R> Service<Request<Body>> for Split<A, B>
where
    A: Service<Request<Body>, Response = Response<R>, Error = Infallible>,
    A::Future: Send + 'static,
    B: Service<Request<Body>, Response = Response<R>, Error = Infallible>,
    B::Future: Send + 'static,
{
    type Response = Response<R>;
    type Error = Infallible;
    type Future = BoxFuture<R>;

    // The generated services are always ready.
    fn poll_ready(&mut self, _cx: &mut Context<'_>) -> Poll<Result<(), Infallible>> {
        Poll::Ready(Ok(()))
    }

    fn call(&mut self, request: Request<Body>) -> BoxFuture<R> {
        if (self.takes)(request.uri().path()) {
            Box::pin(self.first.call(request))
        } else {
            Box::pin(self.second.call(request))
        }
    }
}
