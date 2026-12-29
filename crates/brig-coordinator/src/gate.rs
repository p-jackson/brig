use std::convert::Infallible;
use std::future::ready;

use brig_domain::TokenHash;
use brig_proto::worker::RefusalReason;
use brig_proto::{has_supported_protocol_version, is_worker_call};
use tonic::body::Body;
use tonic::codegen::http::header::{AUTHORIZATION, CONTENT_TYPE};
use tonic::codegen::http::{HeaderMap, Method, Request, Response};
use tonic::codegen::{BoxFuture, Context, Poll, Service};
use tonic::{Code, Status};

const GRPC_CONTENT_TYPES: [&str; 2] = ["application/grpc", "application/grpc+proto"];

pub trait Check: Fn(&Request<Body>) -> Result<(), Status> + Clone + Send + 'static {}

impl<C: Fn(&Request<Body>) -> Result<(), Status> + Clone + Send + 'static> Check for C {}

#[derive(Clone)]
pub struct Gate<S, C> {
    service: S,
    check: C,
}

impl<S, C: Check> Gate<S, C> {
    pub fn new(service: S, check: C) -> Self {
        Self { service, check }
    }
}

impl<S, C> Service<Request<Body>> for Gate<S, C>
where
    S: Service<
            Request<Body>,
            Response = Response<Body>,
            Error = Infallible,
            Future = BoxFuture<Response<Body>, Infallible>,
        >,
    C: Check,
{
    type Response = S::Response;
    type Error = S::Error;
    type Future = S::Future;

    fn poll_ready(&mut self, context: &mut Context<'_>) -> Poll<Result<(), Infallible>> {
        self.service.poll_ready(context)
    }

    fn call(&mut self, request: Request<Body>) -> Self::Future {
        match (self.check)(&request) {
            Ok(()) => {
                let answer = self.service.call(request);
                Box::pin(async move { Ok(blame_the_caller_for_bad_framing(answer.await?)) })
            }
            Err(refusal) => Box::pin(ready(Ok(refusal.into_http()))),
        }
    }
}

pub fn worker_check(token_hash: TokenHash) -> impl Check {
    move |request| {
        let headers = request.headers();
        if !bearer_token(headers).is_some_and(|token| token_hash.matches(token)) {
            return Err(Status::unauthenticated(
                "this port needs the token of the Worker it belongs to",
            ));
        }
        if !is_worker_call(request.uri().path()) {
            return Ok(());
        }
        if !has_supported_protocol_version(headers) {
            return Err(RefusalReason::Version.status());
        }
        check_grpc(request)
    }
}

pub fn check_grpc(request: &Request<Body>) -> Result<(), Status> {
    let content_type = request.headers().get(CONTENT_TYPE);
    let is_grpc = request.method() == Method::POST
        && content_type.is_some_and(|given| GRPC_CONTENT_TYPES.iter().any(|known| given == known));
    if is_grpc {
        Ok(())
    } else {
        Err(RefusalReason::NotGrpc.status())
    }
}

fn blame_the_caller_for_bad_framing(answer: Response<Body>) -> Response<Body> {
    let is_tonics_own_internal = Status::from_header_map(answer.headers())
        .is_some_and(|status| status.code() == Code::Internal && status.details().is_empty());
    if is_tonics_own_internal {
        RefusalReason::NotOneMessage.status().into_http()
    } else {
        answer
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
