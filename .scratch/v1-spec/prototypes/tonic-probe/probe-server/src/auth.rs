//! Bearer-token check, compared in constant time. Three placements, all
//! tried (select with BRIG_AUTH):
//!
//! * `layer`: `BearerLayer`, a hand-written tower layer given to
//!   `Server::builder().layer(..)`. It sits in front of everything served on
//!   the listener, so it also covers paths no service claims.
//! * `interceptor-layer`: the same check as a tonic interceptor closure,
//!   placed server-wide with `tonic::service::InterceptorLayer`.
//! * `interceptor`: the closure attached to the generated service with
//!   `InterceptedService::new`. Unknown paths never reach it.
use std::future::{Future, ready};
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};

use http::{HeaderMap, Request, Response};
use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;
use tonic::{Status, body::Body};
use tower_layer::Layer;
use tower_service::Service;

pub struct Bearer {
    expected: [u8; 32],
}

impl Bearer {
    pub fn new(token: &str) -> Self {
        Self { expected: Sha256::digest(format!("Bearer {token}")).into() }
    }

    pub fn check(&self, headers: &HeaderMap) -> Result<(), Status> {
        let presented = headers.get("authorization").map(|v| v.as_bytes()).unwrap_or_default();
        // Hash first so the comparison is fixed-length, then compare in
        // constant time.
        let presented: [u8; 32] = Sha256::digest(presented).into();
        if bool::from(presented.ct_eq(&self.expected)) {
            Ok(())
        } else {
            Err(Status::unauthenticated("missing or invalid bearer token"))
        }
    }
}

/// The interceptor form: a closure over `tonic::Request<()>`. It never sees
/// the body.
pub fn interceptor(
    bearer: Arc<Bearer>,
) -> impl FnMut(tonic::Request<()>) -> Result<tonic::Request<()>, Status> + Clone {
    move |request| bearer.check(request.metadata().as_ref()).map(|()| request)
}

/// The tower-layer form. `None` lets everything through (other BRIG_AUTH modes).
#[derive(Clone)]
pub struct BearerLayer(pub Option<Arc<Bearer>>);

impl<S> Layer<S> for BearerLayer {
    type Service = BearerGate<S>;

    fn layer(&self, inner: S) -> Self::Service {
        BearerGate { inner, bearer: self.0.clone() }
    }
}

#[derive(Clone)]
pub struct BearerGate<S> {
    inner: S,
    bearer: Option<Arc<Bearer>>,
}

impl<S, B, R> Service<Request<B>> for BearerGate<S>
where
    S: Service<Request<B>, Response = Response<R>>,
    S::Future: Send + 'static,
    S::Error: Send + 'static,
    // The inner body is re-wrapped as tonic's `Body` because the refusal
    // needs a body type it can construct, and the body type of a service
    // wrapped in a tonic interceptor has no `Default`.
    R: http_body::Body<Data = bytes::Bytes> + Send + 'static,
    R::Error: Into<Box<dyn std::error::Error + Send + Sync>>,
{
    type Response = Response<Body>;
    type Error = S::Error;
    type Future = Pin<Box<dyn Future<Output = Result<Self::Response, Self::Error>> + Send>>;

    fn poll_ready(&mut self, cx: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
        self.inner.poll_ready(cx)
    }

    fn call(&mut self, request: Request<B>) -> Self::Future {
        if let Some(bearer) = &self.bearer
            && let Err(status) = bearer.check(request.headers())
        {
            // The request, body included, is dropped here without being polled.
            return Box::pin(ready(Ok(status.into_http())));
        }
        let response = self.inner.call(request);
        Box::pin(async move { Ok(response.await?.map(Body::new)) })
    }
}
