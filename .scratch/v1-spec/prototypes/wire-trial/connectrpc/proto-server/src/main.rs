//! proto-server: throwaway Coordinator stand-in for the wire-protocol trial.
//!
//!   proto-server <WORKER_TCP_ADDR> <UNIX_SOCKET_PATH> <BEARER_TOKEN>
//!
//! (or BRIG_WORKER_ADDR / BRIG_HOST_SOCKET / BRIG_TOKEN). Optional env:
//!   BRIG_STRICT=interceptor|handler|off   unknown-field refusal (default interceptor)
//!   BRIG_AUTH=head|layer                  where the bearer check runs (default head)
//!   BRIG_MAX_DEADLINE_SECS=N              deadline cap (default 660)
#![allow(refining_impl_trait)]

mod auth;
mod log;
mod serve;
mod strict;

use std::{future::Future, pin::Pin, sync::Arc, time::Duration};

use brig_proto::brig::{host::v1 as host, worker::v1 as worker};
use connectrpc::{
    ConnectRpcService, DeadlinePolicy, Limits, RequestContext, Response, Router, ServiceRequest,
    ServiceResult,
};
use sha2::{Digest, Sha256};

const SMALL_BODY: usize = 64 * 1024;
const ATTACHMENT_BODY: usize = 2 * 1024 * 1024;
const MAX_HOLD_SECS: u32 = 600;

struct Coordinator {
    strict_in_handler: bool,
}

impl Coordinator {
    fn check<Req: connectrpc::HasMessageView>(
        &self,
        req: &ServiceRequest<'_, Req>,
    ) -> Result<(), connectrpc::ConnectError> {
        if self.strict_in_handler { strict::refuse_unknown_fields(req) } else { Ok(()) }
    }
}

impl worker::WorkerService for Coordinator {
    async fn next_task(
        &self,
        _ctx: RequestContext,
        req: ServiceRequest<'_, worker::NextTaskRequest>,
    ) -> ServiceResult<worker::NextTaskResponse> {
        self.check(&req)?;
        Response::ok(worker::NextTaskResponse {
            task_id: "task-0001".into(),
            title: format!("first task for worker {:?}", req.worker_id),
            ..Default::default()
        })
    }

    async fn await_decision(
        &self,
        ctx: RequestContext,
        req: ServiceRequest<'_, worker::AwaitDecisionRequest>,
    ) -> ServiceResult<worker::AwaitDecisionResponse> {
        self.check(&req)?;
        let hold = req.hold_seconds.min(MAX_HOLD_SECS);
        println!(
            "{} await-decision holding {hold}s (asked {}), deadline in {:?}",
            log::now(),
            req.hold_seconds,
            ctx.time_remaining()
        );
        tokio::time::sleep(Duration::from_secs(hold.into())).await;
        Response::ok(worker::AwaitDecisionResponse {
            decided: false,
            held_seconds: hold,
            ..Default::default()
        })
    }

    async fn add_attachment(
        &self,
        _ctx: RequestContext,
        req: ServiceRequest<'_, worker::AddAttachmentRequest>,
    ) -> ServiceResult<worker::AddAttachmentResponse> {
        self.check(&req)?;
        Response::ok(worker::AddAttachmentResponse {
            byte_count: req.content.len() as u64,
            sha256_hex: hex(&Sha256::digest(req.content)),
            ..Default::default()
        })
    }
}

impl host::HostService for Coordinator {
    async fn list_tasks(
        &self,
        _ctx: RequestContext,
        req: ServiceRequest<'_, host::ListTasksRequest>,
    ) -> ServiceResult<host::ListTasksResponse> {
        self.check(&req)?;
        let task = |id: &str, title: &str, state: &str| host::TaskSummary {
            task_id: id.into(),
            title: title.into(),
            state: state.into(),
            ..Default::default()
        };
        Response::ok(host::ListTasksResponse {
            tasks: vec![
                task("task-0001", "first task", "claimed"),
                task("task-0002", "second task", "ready"),
            ],
            ..Default::default()
        })
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Limits, deadline policy and (optionally) the generic unknown-field refusal.
fn harden(router: Router, strict_interceptor: bool, max_deadline: Duration) -> ConnectRpcService {
    let small = Limits::default()
        .with_max_request_body_size(SMALL_BODY)
        .with_max_message_size(SMALL_BODY);
    let attachment = Limits::default()
        .with_max_request_body_size(ATTACHMENT_BODY)
        .with_max_message_size(ATTACHMENT_BODY);
    let router = router
        .with_route_limits(worker::WORKER_SERVICE_ADD_ATTACHMENT_SPEC.procedure, attachment);
    let service = ConnectRpcService::new(router).with_limits(small).with_deadline_policy(
        DeadlinePolicy::new().with_max(max_deadline).with_default_timeout(max_deadline),
    );
    if strict_interceptor { service.with_interceptor(strict::RefuseUnknownFields) } else { service }
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let mut args = std::env::args().skip(1);
    let mut arg = |env: &str| {
        args.next().or_else(|| std::env::var(env).ok()).ok_or(format!(
            "usage: proto-server <WORKER_TCP_ADDR> <UNIX_SOCKET_PATH> <BEARER_TOKEN> (missing {env})"
        ))
    };
    let (worker_addr, socket_path, token) =
        (arg("BRIG_WORKER_ADDR")?, arg("BRIG_HOST_SOCKET")?, arg("BRIG_TOKEN")?);
    let strict = std::env::var("BRIG_STRICT").unwrap_or_else(|_| "interceptor".into());
    let max_deadline = Duration::from_secs(
        std::env::var("BRIG_MAX_DEADLINE_SECS").ok().and_then(|s| s.parse().ok()).unwrap_or(660),
    );
    let auth_mode = std::env::var("BRIG_AUTH").unwrap_or_else(|_| "head".into());
    let coordinator = Arc::new(Coordinator { strict_in_handler: strict == "handler" });
    let strict_interceptor = strict == "interceptor";

    // Worker port: WorkerService only, bearer token required.
    // (One struct implements both service traits, so `add_service` needs the
    // generated marker type spelled out to pick which service to register.)
    let worker_router = Router::new()
        .add_service::<_, worker::WorkerServiceRegisterMarker>(coordinator.clone());
    let bearer = Arc::new(auth::BearerAuth::new(&token));
    let worker_service = harden(worker_router, strict_interceptor, max_deadline);
    let (worker_service, worker_gate) = if auth_mode == "layer" {
        (worker_service, Some(bearer))
    } else {
        (worker_service.with_interceptor_arc(bearer), None)
    };
    // Host socket: HostService and WorkerService, no token (trusted caller).
    let host_router = Router::new()
        .add_service::<_, host::HostServiceRegisterMarker>(coordinator.clone())
        .add_service::<_, worker::WorkerServiceRegisterMarker>(coordinator);
    let host_service = harden(host_router, strict_interceptor, max_deadline);

    let _ = std::fs::remove_file(&socket_path);
    let unix = tokio::net::UnixListener::bind(&socket_path)?;
    println!(
        "{} listening worker={worker_addr} (HTTP/1.1 only, WorkerService) host=unix:{socket_path} (HostService+WorkerService) strict={strict} auth={auth_mode} max-deadline={max_deadline:?} pid={}",
        log::now(),
        std::process::id()
    );

    let worker_handler =
        move |req| log::logged("worker", worker_gate.clone(), worker_service.clone(), req);
    // The Worker listener is TCP in the design. `unix:PATH` exists only so
    // the local forward-proxy test can keep to a single TCP port.
    let worker_loop: Pin<Box<dyn Future<Output = ()>>> = match worker_addr.strip_prefix("unix:") {
        Some(path) => {
            let _ = std::fs::remove_file(path);
            let listener = tokio::net::UnixListener::bind(path)?;
            Box::pin(async move {
                let accept = || async { listener.accept().await.map(|(stream, _peer)| stream) };
                serve::serve_h1("worker", accept, worker_handler).await
            })
        }
        None => {
            let listener = tokio::net::TcpListener::bind(&worker_addr).await?;
            Box::pin(async move {
                let accept = || async {
                    let (stream, _peer) = listener.accept().await?;
                    stream.set_nodelay(true)?;
                    Ok(stream)
                };
                serve::serve_h1("worker", accept, worker_handler).await
            })
        }
    };
    let host_loop = serve::serve_h1(
        "host-unix",
        || async { unix.accept().await.map(|(stream, _peer)| stream) },
        move |req| log::logged("host-unix", None, host_service.clone(), req),
    );
    let mut term = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())?;
    tokio::select! {
        () = worker_loop => {}
        () = host_loop => {}
        _ = tokio::signal::ctrl_c() => {}
        _ = term.recv() => {}
    }
    let _ = std::fs::remove_file(&socket_path);
    if let Some(path) = worker_addr.strip_prefix("unix:") {
        let _ = std::fs::remove_file(path);
    }
    println!("{} stopped", log::now());
    Ok(())
}
