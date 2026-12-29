use std::convert::Infallible;
use std::future::ready;

use brig_domain::TokenHash;
use brig_proto::{PROTOCOL_VERSION, has_supported_protocol_version, is_worker_call};
use tonic::Status;
use tonic::body::Body;
use tonic::codegen::http::header::AUTHORIZATION;
use tonic::codegen::http::{HeaderMap, Request, Response};
use tonic::codegen::{BoxFuture, Context, Poll, Service};

#[derive(Clone)]
pub struct Gate<S> {
    token_hash: TokenHash,
    service: S,
}

impl<S> Gate<S> {
    pub fn new(token_hash: TokenHash, service: S) -> Self {
        Self {
            token_hash,
            service,
        }
    }

    fn check(&self, request: &Request<Body>) -> Result<(), Status> {
        let headers = request.headers();
        if !bearer_token(headers).is_some_and(|token| self.token_hash.matches(token)) {
            return Err(Status::unauthenticated(
                "this port needs the token of the Worker it belongs to",
            ));
        }
        if is_worker_call(request.uri().path()) && !has_supported_protocol_version(headers) {
            return Err(Status::failed_precondition(format!(
                "the Coordinator speaks protocol version {PROTOCOL_VERSION} and this call does \
                 not: the Worker must be recreated"
            )));
        }
        Ok(())
    }
}

impl<S> Service<Request<Body>> for Gate<S>
where
    S: Service<
            Request<Body>,
            Response = Response<Body>,
            Error = Infallible,
            Future = BoxFuture<Response<Body>, Infallible>,
        >,
{
    type Response = S::Response;
    type Error = S::Error;
    type Future = S::Future;

    fn poll_ready(&mut self, context: &mut Context<'_>) -> Poll<Result<(), Infallible>> {
        self.service.poll_ready(context)
    }

    fn call(&mut self, request: Request<Body>) -> Self::Future {
        match self.check(&request) {
            Ok(()) => self.service.call(request),
            Err(refusal) => Box::pin(ready(Ok(refusal.into_http()))),
        }
    }
}

fn bearer_token(headers: &HeaderMap) -> Option<&[u8]> {
    let mut values = headers.get_all(AUTHORIZATION).iter();
    let value = values.next()?;
    if values.next().is_some() {
        return None;
    }
    value.as_bytes().strip_prefix(b"Bearer ")
}
