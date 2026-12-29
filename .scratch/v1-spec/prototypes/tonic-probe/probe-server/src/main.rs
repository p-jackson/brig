//! probe-server: throwaway Coordinator stand-in for the tonic probe.
//!
//!   probe-server <WORKER_TCP_ADDR> <UNIX_SOCKET_PATH> <BEARER_TOKEN>
//!
//! Optional env:
//!   BRIG_AUTH=layer|interceptor-layer|interceptor|off   where the bearer check runs (default layer)
//!   BRIG_STRICT=on|off            unknown-field refusal in the codec (default on)
//!   BRIG_CAP=service|split        one decode cap for the service, or a small cap
//!                                 with a larger one for AddAttachment (default service)
//!   BRIG_TIMEOUT_SECS=N           Server::timeout (default: not set)
//!   BRIG_KEEPALIVE_SECS=N         Server::http2_keepalive_interval (default: not set)
//!   BRIG_MAX_STREAMS=N            Server::max_concurrent_streams (default: not set)
//!   BRIG_MAX_LOCAL_RESETS=N       Server::http2_max_local_error_reset_streams (default: not set)
//!   BRIG_WINDOW=N                 HTTP/2 stream and connection windows (default: not set)
//!   BRIG_MAX_CONNS=N              connection cap on the Worker listener (default: none)
//!   BRIG_ACCEPT_HTTP1=1           Server::accept_http1(true) (default: off)
#![cfg_attr(feature = "router", allow(dead_code))]
mod auth;
mod fuzz_shapes;
mod log;
mod split;

use std::future::Future;
use std::io;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

use brig_proto::brig::host::v1::{self as host, host_service_server as host_server};
use brig_proto::brig::worker::v1::{self as worker, worker_service_server as worker_server};
use brig_proto::probe::v1::{self as probe, probe_service_server as probe_server};
use sha2::{Digest, Sha256};
use tokio::net::{TcpListener, UnixListener};
use tokio::sync::{Semaphore, mpsc, watch};
use tokio_stream::wrappers::ReceiverStream;
use tonic::service::{InterceptorLayer, interceptor::InterceptedService};
use tonic::transport::Server;
use tonic::{Request, Response, Status};

use crate::log::CountingIo;

/// About 1.1 MiB: a 1 MiB attachment plus its label and field framing.
const ATTACHMENT_CAP: usize = 1024 * 1024 + 100 * 1024;
const SMALL_CAP: usize = 64 * 1024;
const MAX_HOLD_SECS: u32 = 600;
const ADD_ATTACHMENT_PATH: &str = "/brig.worker.v1.WorkerService/AddAttachment";

struct Coordinator;

#[tonic::async_trait]
impl worker_server::WorkerService for Coordinator {
    async fn next_task(
        &self,
        request: Request<worker::NextTaskRequest>,
    ) -> Result<Response<worker::NextTaskResponse>, Status> {
        Ok(Response::new(worker::NextTaskResponse {
            task_id: "task-0001".into(),
            title: format!("first task for worker {:?}", request.get_ref().worker_id),
        }))
    }

    async fn await_decision(
        &self,
        request: Request<worker::AwaitDecisionRequest>,
    ) -> Result<Response<worker::AwaitDecisionResponse>, Status> {
        let hold = request.get_ref().hold_seconds.min(MAX_HOLD_SECS);
        println!(
            "{} await-decision holding {hold}s, grpc-timeout header {:?}",
            log::now(),
            request.metadata().get("grpc-timeout")
        );
        tokio::time::sleep(Duration::from_secs(hold.into())).await;
        println!("{} await-decision answering after {hold}s", log::now());
        Ok(Response::new(worker::AwaitDecisionResponse { decided: false, held_seconds: hold }))
    }

    async fn add_attachment(
        &self,
        request: Request<worker::AddAttachmentRequest>,
    ) -> Result<Response<worker::AddAttachmentResponse>, Status> {
        let content = &request.get_ref().content;
        Ok(Response::new(worker::AddAttachmentResponse {
            byte_count: content.len() as u64,
            sha256_hex: Sha256::digest(content).iter().map(|b| format!("{b:02x}")).collect(),
        }))
    }
}

#[tonic::async_trait]
impl host_server::HostService for Coordinator {
    async fn list_tasks(
        &self,
        _request: Request<host::ListTasksRequest>,
    ) -> Result<Response<host::ListTasksResponse>, Status> {
        let task = |id: &str, title: &str, state: &str| host::TaskSummary {
            task_id: id.into(),
            title: title.into(),
            state: state.into(),
        };
        Ok(Response::new(host::ListTasksResponse {
            tasks: vec![
                task("task-0001", "first task", "claimed"),
                task("task-0002", "second task", "ready"),
            ],
        }))
    }
}

#[tonic::async_trait]
impl probe_server::ProbeService for Coordinator {
    async fn echo(&self, request: Request<probe::Canon>) -> Result<Response<probe::Canon>, Status> {
        Ok(Response::new(request.into_inner()))
    }
}

fn env(name: &str) -> Option<String> {
    std::env::var(name).ok()
}

fn env_num<T: std::str::FromStr>(name: &str) -> Option<T> {
    env(name).and_then(|v| v.parse().ok())
}

/// The serving knobs, the same for both listeners.
fn builder() -> Server {
    let mut server = Server::builder()
        .http2_keepalive_interval(env_num("BRIG_KEEPALIVE_SECS").map(Duration::from_secs))
        .max_concurrent_streams(env_num::<u32>("BRIG_MAX_STREAMS"))
        .http2_max_local_error_reset_streams(env_num::<usize>("BRIG_MAX_LOCAL_RESETS"))
        .initial_stream_window_size(env_num::<u32>("BRIG_WINDOW"))
        .initial_connection_window_size(env_num::<u32>("BRIG_WINDOW"))
        .accept_http1(env("BRIG_ACCEPT_HTTP1").is_some());
    if let Some(secs) = env_num("BRIG_TIMEOUT_SECS") {
        server = server.timeout(Duration::from_secs(secs));
    }
    server
}

/// A listener we accept on ourselves, handed to tonic as a stream. The
/// permit travels inside the connection, so `cap` bounds open connections.
fn incoming<A, Fut, T>(
    name: &'static str,
    cap: Option<usize>,
    mut accept: A,
) -> ReceiverStream<io::Result<CountingIo<T>>>
where
    A: FnMut() -> Fut + Send + 'static,
    Fut: Future<Output = io::Result<T>> + Send,
    T: Send + 'static,
{
    let (tx, rx) = mpsc::channel(1);
    let slots = cap.map(|n| Arc::new(Semaphore::new(n)));
    tokio::spawn(async move {
        loop {
            let permit = match &slots {
                Some(s) => Some(s.clone().acquire_owned().await.expect("semaphore open")),
                None => None,
            };
            let accepted = tokio::select! {
                // tonic drops the stream when the shutdown signal fires.
                () = tx.closed() => break,
                accepted = accept() => accepted,
            };
            if tx.send(accepted.map(|io| CountingIo::new(name, io, permit))).await.is_err() {
                break;
            }
        }
        println!("{} [{name}] listener closed", log::now());
    });
    ReceiverStream::new(rx)
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let mut args = std::env::args().skip(1);
    let mut arg = |what: &str| {
        args.next().ok_or(format!(
            "usage: probe-server <WORKER_TCP_ADDR> <UNIX_SOCKET_PATH> <BEARER_TOKEN> (missing {what})"
        ))
    };
    let (worker_addr, socket_path, token) = (arg("address")?, arg("socket")?, arg("token")?);
    let auth_mode = env("BRIG_AUTH").unwrap_or_else(|| "layer".into());
    let strict = env("BRIG_STRICT").as_deref() != Some("off");
    let cap_mode = env("BRIG_CAP").unwrap_or_else(|| "service".into());
    brig_proto::strict::STRICT.store(strict, Ordering::Relaxed);

    let coordinator = Arc::new(Coordinator);
    let bearer = Arc::new(auth::Bearer::new(&token));

    // Worker port: WorkerService only. Nothing else is constructed for it.
    let worker_with_cap = |cap: usize| {
        let service =
            worker_server::WorkerServiceServer::from_arc(coordinator.clone()).max_decoding_message_size(cap);
        // Per-service interceptor placement; in the other modes it lets everything through.
        let gate = (auth_mode == "interceptor").then(|| auth::interceptor(bearer.clone()));
        InterceptedService::new(service, move |request: Request<()>| match &gate {
            Some(gate) => gate.clone()(request),
            None => Ok(request),
        })
    };
    // The cap is a field of the generated service struct, so a second cap
    // means a second instance, picked by path.
    #[cfg(not(feature = "router"))]
    let worker_service = split::Split {
        takes: if cap_mode == "split" { |path| path == ADD_ATTACHMENT_PATH } else { |_| true },
        first: worker_with_cap(ATTACHMENT_CAP),
        second: worker_with_cap(SMALL_CAP),
    };
    // With tonic's router the generated service sits behind axum's path
    // matching, so a per-service interceptor is not asked about other paths.
    #[cfg(feature = "router")]
    let worker_service = tonic::service::Routes::new(worker_with_cap(ATTACHMENT_CAP));

    // Host socket: HostService, WorkerService and the probe-only ProbeService, no token.
    let host_worker =
        worker_server::WorkerServiceServer::from_arc(coordinator.clone()).max_decoding_message_size(ATTACHMENT_CAP);
    let host_host = host_server::HostServiceServer::from_arc(coordinator.clone());
    let host_probe = probe_server::ProbeServiceServer::from_arc(coordinator.clone());
    #[cfg(feature = "router")]
    let host_service =
        tonic::service::Routes::new(host_host).add_service(host_probe).add_service(host_worker);
    #[cfg(not(feature = "router"))]
    let host_service = split::Split {
        takes: |path| path.starts_with("/brig.host.v1.HostService/"),
        first: host_host,
        second: split::Split {
            takes: |path| path.starts_with("/probe.v1.ProbeService/"),
            first: host_probe,
            second: host_worker,
        },
    };

    let tcp = Arc::new(TcpListener::bind(&worker_addr).await?);
    let _ = std::fs::remove_file(&socket_path);
    let unix = Arc::new(UnixListener::bind(&socket_path)?);
    println!(
        "{} listening worker={worker_addr} (WorkerService) host=unix:{socket_path} (HostService+ProbeService+WorkerService) routing={} auth={auth_mode} strict={strict} cap={cap_mode} timeout={:?} keepalive={:?} max-streams={:?} max-local-resets={:?} window={:?} max-conns={:?} accept-http1={} pid={}",
        log::now(),
        if cfg!(feature = "router") { "tonic Routes/axum" } else { "hand-written split" },
        env("BRIG_TIMEOUT_SECS"),
        env("BRIG_KEEPALIVE_SECS"),
        env("BRIG_MAX_STREAMS"),
        env("BRIG_MAX_LOCAL_RESETS"),
        env("BRIG_WINDOW"),
        env("BRIG_MAX_CONNS"),
        env("BRIG_ACCEPT_HTTP1").is_some(),
        std::process::id()
    );

    let (stop_tx, stop_rx) = watch::channel(());
    let stopped = |mut rx: watch::Receiver<()>| async move {
        let _ = rx.changed().await;
    };

    let worker_incoming = incoming("worker", env_num("BRIG_MAX_CONNS"), move || {
        let tcp = tcp.clone();
        async move {
            let (stream, _peer) = tcp.accept().await?;
            // serve_with_incoming ignores Server::tcp_nodelay, so set it here.
            stream.set_nodelay(true)?;
            Ok(stream)
        }
    });
    let worker_server = builder()
        .layer(log::LogLayer)
        .layer(auth::BearerLayer((auth_mode == "layer").then(|| bearer.clone())))
        .layer(InterceptorLayer::new({
            let gate = (auth_mode == "interceptor-layer").then(|| auth::interceptor(bearer.clone()));
            move |request: Request<()>| match &gate {
                Some(gate) => gate.clone()(request),
                None => Ok(request),
            }
        }))
        .serve_with_incoming_shutdown(worker_service, worker_incoming, stopped(stop_rx.clone()));

    let host_incoming = incoming("host-unix", None, move || {
        let unix = unix.clone();
        async move { unix.accept().await.map(|(stream, _peer)| stream) }
    });
    let host_server = builder()
        .layer(log::LogLayer)
        .serve_with_incoming_shutdown(host_service, host_incoming, stopped(stop_rx));

    let worker_task = tokio::spawn(async move {
        let result = worker_server.await;
        println!("{} [worker] drained: {result:?}", log::now());
    });
    let host_task = tokio::spawn(async move {
        let result = host_server.await;
        println!("{} [host-unix] drained: {result:?}", log::now());
    });

    let mut term = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())?;
    tokio::select! {
        _ = tokio::signal::ctrl_c() => {}
        _ = term.recv() => {}
    }
    println!("{} signal received, shutting down gracefully", log::now());
    let _ = stop_tx.send(());
    let _ = tokio::join!(worker_task, host_task);
    println!(
        "{} stopped; socket file still exists: {}",
        log::now(),
        std::path::Path::new(&socket_path).exists()
    );
    let _ = std::fs::remove_file(&socket_path);
    Ok(())
}
