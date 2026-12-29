use std::io;
use std::sync::Arc;
use std::time::Duration;

use brig_proto::host::host_service_server::{HostService, HostServiceServer};
use brig_proto::host::{GetStatusRequest, GetStatusResponse};
use brig_proto::{PROTOCOL_VERSION, has_supported_protocol_version};
use tokio::net::UnixListener;
use tokio::sync::oneshot;
use tokio_stream::wrappers::UnixListenerStream;
use tokio_stream::{Stream, StreamExt};
use tonic::transport::Server;
use tonic::{Request, Response, Status, transport};

use crate::Clock;
use crate::coordinator::Coordinator;

const TIME_TO_FINISH: Duration = Duration::from_secs(5);
const PAUSE_AFTER_FAILED_ACCEPT: Duration = Duration::from_secs(1);

struct Host(Arc<Coordinator>);

#[tonic::async_trait]
impl HostService for Host {
    async fn get_status(
        &self,
        _: Request<GetStatusRequest>,
    ) -> Result<Response<GetStatusResponse>, Status> {
        let status = self.0.status();
        Ok(Response::new(GetStatusResponse {
            version: status.version.into(),
            commit: status.commit.into(),
            protocol_version: status.protocol_version,
            uptime_ms: Some(status.uptime.as_millis().try_into().unwrap_or(u64::MAX)),
        }))
    }
}

pub async fn serve(
    coordinator: Arc<Coordinator>,
    listener: UnixListener,
    stop: impl Future<Output = ()>,
) -> Result<(), transport::Error> {
    let clock = coordinator.clock().clone();
    let (running, stopped) = oneshot::channel::<()>();
    let server = Server::builder().serve_with_incoming_shutdown(
        HostServiceServer::with_interceptor(Host(coordinator), check_protocol_version),
        pause_after_failures(UnixListenerStream::new(listener), clock.clone()),
        async {
            let _ = stopped.await;
        },
    );
    let deadline = async {
        stop.await;
        tracing::info!("the Coordinator is stopping");
        drop(running);
        clock.sleep(TIME_TO_FINISH).await;
    };
    tokio::select! {
        result = server => result,
        () = deadline => {
            tracing::warn!("dropped the connections that were still open");
            Ok(())
        }
    }
}

fn pause_after_failures<C>(
    connections: impl Stream<Item = io::Result<C>>,
    clock: Clock,
) -> impl Stream<Item = io::Result<C>> {
    connections.then(move |connection| {
        let clock = clock.clone();
        async move {
            if let Err(error) = &connection {
                tracing::warn!(%error, "could not accept a connection");
                clock.sleep(PAUSE_AFTER_FAILED_ACCEPT).await;
            }
            connection
        }
    })
}

fn check_protocol_version(request: Request<()>) -> Result<Request<()>, Status> {
    if has_supported_protocol_version(request.metadata()) {
        Ok(request)
    } else {
        Err(Status::failed_precondition(format!(
            "the running Coordinator speaks protocol version {PROTOCOL_VERSION} and this call does \
             not: restart the Coordinator"
        )))
    }
}

#[cfg(test)]
#[expect(
    clippy::disallowed_methods,
    reason = "these tests time the system clock's waits with tokio's paused time"
)]
mod tests {
    use std::fs;
    use std::path::{Path, PathBuf};

    use brig_proto::host::host_service_client::HostServiceClient;
    use brig_proto::{PROTOCOL_VERSION_HEADER, send_protocol_version};
    use jiff::Timestamp;
    use prost::Message;
    use tempfile::TempDir;
    use tokio::net::UnixStream;
    use tokio::sync::watch;
    use tokio::task::JoinHandle;
    use tokio::time::{Instant, pause, timeout};
    use tonic::Code;
    use tonic::client::Grpc;
    use tonic::codegen::http::uri::PathAndQuery;
    use tonic::transport::{Channel, Endpoint};
    use tonic_prost::ProstCodec;

    use super::*;
    use crate::Paths;
    use crate::store::Store;

    struct Served {
        directory: TempDir,
        stop: oneshot::Sender<()>,
        server: JoinHandle<Result<(), transport::Error>>,
    }

    impl Served {
        async fn new(clock: Clock) -> Self {
            let directory = tempfile::tempdir().unwrap();
            let paths = Paths::under(directory.path());
            fs::create_dir(paths.data_directory()).unwrap();
            let store = Store::open(&paths).await.unwrap();
            let coordinator = Arc::new(Coordinator::start(store, clock).await.unwrap());
            let listener = UnixListener::bind(directory.path().join("s")).unwrap();
            let (stop, stopped) = oneshot::channel();
            let server = tokio::spawn(serve(coordinator, listener, async {
                let _ = stopped.await;
            }));
            Self {
                directory,
                stop,
                server,
            }
        }

        fn socket(&self) -> PathBuf {
            self.directory.path().join("s")
        }
    }

    async fn channel(socket: &Path) -> Channel {
        Endpoint::from_shared(format!("unix://{}", socket.display()))
            .unwrap()
            .connect()
            .await
            .unwrap()
    }

    #[tokio::test]
    async fn get_status_answers_with_this_build() {
        let served = Served::new(Clock::system()).await;
        let channel = channel(&served.socket()).await;
        let answer = HostServiceClient::with_interceptor(channel, send_protocol_version)
            .get_status(GetStatusRequest {})
            .await
            .unwrap()
            .into_inner();
        assert_eq!(answer.version, crate::VERSION);
        assert_eq!(answer.commit, crate::COMMIT);
        assert_eq!(answer.protocol_version, PROTOCOL_VERSION);
    }

    #[tokio::test]
    async fn the_uptime_follows_the_injected_clock_and_is_never_less_than_nothing() {
        let (time, clock) = watch::channel(Timestamp::constant(1_000, 0));
        let served = Served::new(Clock::set_by(clock)).await;
        let channel = channel(&served.socket()).await;
        let mut client = HostServiceClient::with_interceptor(channel, send_protocol_version);
        for (second, uptime_ms) in [(1_000, 0), (2_200, 1_200_000), (900, 0)] {
            time.send(Timestamp::constant(second, 0)).unwrap();
            let answer = client.get_status(GetStatusRequest {}).await.unwrap();
            assert_eq!(answer.into_inner().uptime_ms, Some(uptime_ms));
        }
    }

    #[tokio::test]
    async fn another_protocol_version_is_told_to_restart_the_coordinator() {
        let served = Served::new(Clock::system()).await;
        let channel = channel(&served.socket()).await;
        for version in [None, Some(PROTOCOL_VERSION + 1)] {
            let mut request = Request::new(GetStatusRequest {});
            if let Some(version) = version {
                let metadata = request.metadata_mut();
                metadata.insert(PROTOCOL_VERSION_HEADER, version.into());
            }
            let refusal = HostServiceClient::new(channel.clone())
                .get_status(request)
                .await
                .unwrap_err();
            assert_eq!(refusal.code(), Code::FailedPrecondition);
            assert!(refusal.message().ends_with("restart the Coordinator"));
        }
    }

    #[derive(Clone, PartialEq, Message)]
    struct UnknownField {
        #[prost(uint32, tag = "15")]
        value: u32,
    }

    async fn send_unknown_field(channel: Channel, version: u32) -> Status {
        let mut request = Request::new(UnknownField { value: 1 });
        request
            .metadata_mut()
            .insert(PROTOCOL_VERSION_HEADER, version.into());
        let mut client = Grpc::new(channel);
        client.ready().await.unwrap();
        client
            .unary(
                request,
                PathAndQuery::from_static("/brig.host.v1.HostService/GetStatus"),
                ProstCodec::<UnknownField, GetStatusResponse>::default(),
            )
            .await
            .unwrap_err()
    }

    #[tokio::test]
    async fn an_unknown_field_is_refused_after_the_version_is_checked() {
        let served = Served::new(Clock::system()).await;
        let channel = channel(&served.socket()).await;
        let refusal = send_unknown_field(channel.clone(), PROTOCOL_VERSION).await;
        assert_eq!(refusal.code(), Code::InvalidArgument);
        let refusal = send_unknown_field(channel, PROTOCOL_VERSION + 1).await;
        assert_eq!(refusal.code(), Code::FailedPrecondition);
    }

    #[tokio::test(start_paused = true)]
    async fn a_failed_accept_is_followed_by_a_pause() {
        let failure = || Err(io::Error::other("no file descriptors left"));
        let results = tokio_stream::iter([Ok(1), failure(), failure(), Ok(2)]);
        let started = Instant::now();
        let accepted: Vec<_> = pause_after_failures(results, Clock::system())
            .collect()
            .await;
        assert_eq!(started.elapsed(), PAUSE_AFTER_FAILED_ACCEPT * 2);
        assert_eq!(accepted.into_iter().flatten().collect::<Vec<_>>(), [1, 2]);
    }

    #[tokio::test]
    async fn a_silent_connection_is_dropped_when_the_time_to_finish_is_over() {
        let served = Served::new(Clock::system()).await;
        let _silent = UnixStream::connect(served.socket()).await.unwrap();
        let channel = channel(&served.socket()).await;
        HostServiceClient::with_interceptor(channel, send_protocol_version)
            .get_status(GetStatusRequest {})
            .await
            .unwrap();
        pause();
        let asked = Instant::now();
        served.stop.send(()).unwrap();
        timeout(TIME_TO_FINISH * 2, served.server)
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        assert!(asked.elapsed() >= TIME_TO_FINISH);
    }
}
