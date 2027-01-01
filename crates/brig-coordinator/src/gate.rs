use std::convert::Infallible;
use std::future;
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::task::ready;

use brig_domain::TokenHash;
use brig_proto::worker::{Refusal, RefusalReason};
use brig_proto::{EXPORT_CALL, EXPORT_PATH, has_supported_protocol_version, worker_call_name};
use http_body::{Body as HttpBody, Frame, SizeHint};
use tonic::body::Body;
use tonic::codegen::http::header::{AUTHORIZATION, CONTENT_TYPE};
use tonic::codegen::http::{HeaderValue, Method, Request, Response};
use tonic::codegen::{BoxFuture, Bytes, Context, Poll, Service};
use tonic::{Code, Status};

use crate::call_rate::CallRate;
use crate::refusals::Recorder;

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
            Err(refusal) => Box::pin(future::ready(Ok(refusal.into_http()))),
        }
    }
}

#[derive(Clone)]
pub struct Recorded<S> {
    service: S,
    recorder: Recorder,
}

impl<S> Recorded<S> {
    pub fn new(service: S, recorder: Recorder) -> Self {
        Self { service, recorder }
    }
}

impl<S> Service<Request<Body>> for Recorded<S>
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
        let call = call_name(request.uri().path());
        let recorder = self.recorder.clone();
        let is_given_up = Arc::new(AtomicBool::new(false));
        let answer = self.service.call(request.map(|body| {
            Body::new(Watched {
                body,
                is_given_up: Arc::clone(&is_given_up),
            })
        }));
        Box::pin(async move {
            let answer = answer.await?;
            if !is_given_up.load(Ordering::Relaxed) {
                recorder.record_answer(call, &answer);
            }
            Ok(answer)
        })
    }
}

struct Watched {
    body: Body,
    is_given_up: Arc<AtomicBool>,
}

impl HttpBody for Watched {
    type Data = Bytes;
    type Error = Status;

    fn poll_frame(
        mut self: Pin<&mut Self>,
        context: &mut Context<'_>,
    ) -> Poll<Option<Result<Frame<Bytes>, Status>>> {
        let frame = ready!(Pin::new(&mut self.body).poll_frame(context));
        if let Some(Err(status)) = &frame
            && status.code() == Code::Cancelled
        {
            self.is_given_up.store(true, Ordering::Relaxed);
        }
        Poll::Ready(frame)
    }

    fn is_end_stream(&self) -> bool {
        self.body.is_end_stream()
    }

    fn size_hint(&self) -> SizeHint {
        self.body.size_hint()
    }
}

fn call_name(path: &str) -> Option<&'static str> {
    if path == EXPORT_PATH {
        Some(EXPORT_CALL)
    } else {
        worker_call_name(path)
    }
}

pub fn worker_check(
    token_hash: TokenHash,
    rate: CallRate,
    rate_of_exports: CallRate,
) -> impl Check {
    let (rate, rate_of_exports) = (Arc::new(rate), Arc::new(rate_of_exports));
    move |request| {
        let headers = request.headers();
        let authorizations = headers.get_all(AUTHORIZATION).iter();
        if !token_hash.admits(authorizations.map(HeaderValue::as_bytes)) {
            return Err(Status::unauthenticated(
                "this port needs the token of the Worker it belongs to",
            ));
        }
        let path = request.uri().path();
        if call_name(path).is_none() {
            return Ok(());
        }
        let is_export = path == EXPORT_PATH;
        let rate = if is_export { &rate_of_exports } else { &rate };
        rate.take().map_err(|wait| {
            Refusal::from(RefusalReason::TooManyCalls)
                .after(wait)
                .status()
        })?;
        if !is_export && !has_supported_protocol_version(headers) {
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
