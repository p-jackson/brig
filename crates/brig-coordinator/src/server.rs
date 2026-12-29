use std::io;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use tokio::net::UnixListener;
use tokio::sync::mpsc::UnboundedReceiver;
use tokio::sync::watch;
use tokio::task::{JoinError, JoinSet};
use tokio_stream::wrappers::UnixListenerStream;
use tokio_stream::{Stream, StreamExt};
use tonic::transport::server::TcpIncoming;
use tonic::transport::{self, Server};

use crate::Clock;
use crate::coordinator::Coordinator;
use crate::host_service::host_service;
use crate::worker_port::WorkerPort;
use crate::worker_service::worker_service;

const TIME_TO_FINISH: Duration = Duration::from_secs(5);
pub const PAUSE_AFTER_FAILED_ACCEPT: Duration = Duration::from_secs(1);

/// Completes when the Coordinator is told to stop.
pub type Stop = Pin<Box<dyn Future<Output = ()> + Send>>;

pub async fn serve<B: Future<Output = ()>>(
    coordinator: Arc<Coordinator>,
    socket: UnixListener,
    worker_ports: UnboundedReceiver<WorkerPort>,
    board: impl FnOnce(Stop) -> B,
    stop: impl Future<Output = ()>,
) -> Result<(), transport::Error> {
    let clock = coordinator.clock.clone();
    let (running, stopped) = watch::channel(());
    let host = Server::builder().serve_with_incoming_shutdown(
        host_service(Arc::clone(&coordinator)),
        pause_after_failures(UnixListenerStream::new(socket), clock.clone()),
        wait_for(stopped.clone()),
    );
    let board = board(Box::pin(wait_for(stopped.clone())));
    let board = async {
        board.await;
        Ok(())
    };
    let workers = async {
        serve_worker_ports(coordinator, worker_ports, stopped).await;
        Ok(())
    };
    let deadline = async {
        stop.await;
        tracing::info!("the Coordinator is stopping");
        drop(running);
        clock.sleep(TIME_TO_FINISH).await;
    };
    tokio::select! {
        result = async { tokio::try_join!(host, workers, board) } => result.map(|_| ()),
        () = deadline => {
            tracing::warn!("dropped the connections that were still open");
            Ok(())
        }
    }
}

async fn serve_worker_ports(
    coordinator: Arc<Coordinator>,
    mut ports: UnboundedReceiver<WorkerPort>,
    stopped: watch::Receiver<()>,
) {
    let mut servers = JoinSet::new();
    let mut stop = std::pin::pin!(wait_for(stopped.clone()));
    loop {
        tokio::select! {
            () = &mut stop => break,
            Some(port) = ports.recv() => {
                let coordinator = Arc::clone(&coordinator);
                servers.spawn(serve_worker_port(coordinator, port, stopped.clone()));
            }
            Some(ended) = servers.join_next() => log_failure(ended),
        }
    }
    while let Some(ended) = servers.join_next().await {
        log_failure(ended);
    }
}

async fn serve_worker_port(
    coordinator: Arc<Coordinator>,
    port: WorkerPort,
    stopped: watch::Receiver<()>,
) -> Result<(), transport::Error> {
    let clock = coordinator.clock.clone();
    let service = worker_service(coordinator, &port);
    let connections = TcpIncoming::from(port.listener).with_nodelay(Some(true));
    Server::builder()
        .serve_with_incoming_shutdown(
            service,
            pause_after_failures(connections, clock),
            wait_for(stopped),
        )
        .await
}

fn log_failure(ended: Result<Result<(), transport::Error>, JoinError>) {
    let failure = match ended {
        Ok(Ok(())) => return,
        Ok(Err(error)) => error.to_string(),
        Err(error) => error.to_string(),
    };
    tracing::error!(failure, "a Worker's port is no longer served");
}

async fn wait_for(mut stopped: watch::Receiver<()>) {
    let _ = stopped.changed().await;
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

#[cfg(test)]
#[expect(
    clippy::disallowed_methods,
    reason = "these tests time the system clock's waits with tokio's paused time"
)]
pub mod tests {
    use std::fs;
    use std::path::PathBuf;

    use brig_proto::host::GetStatusRequest;
    use brig_proto::host::host_service_client::HostServiceClient;
    use brig_proto::send_protocol_version;
    use tempfile::TempDir;
    use tokio::net::{TcpStream, UnixStream};
    use tokio::sync::oneshot;
    use tokio::task::JoinHandle;
    use tokio::time::{Instant, pause, timeout};
    use tonic::transport::{Channel, Endpoint};

    use super::*;
    use crate::store::Store;
    use crate::{NewWorker, Paths, WorkerPorts};

    pub struct Served {
        pub coordinator: Arc<Coordinator>,
        directory: TempDir,
        stop: oneshot::Sender<()>,
        server: JoinHandle<Result<(), transport::Error>>,
    }

    impl Served {
        pub async fn new(clock: Clock) -> Self {
            let directory = tempfile::tempdir().unwrap();
            fs::create_dir(Paths::under(directory.path()).data_directory()).unwrap();
            Self::on(directory, clock).await
        }

        async fn on(directory: TempDir, clock: Clock) -> Self {
            let store = Store::open(&Paths::under(directory.path())).await.unwrap();
            let (coordinator, worker_ports) =
                Coordinator::start(store, clock, WorkerPorts::OperatingSystem)
                    .await
                    .unwrap();
            let coordinator = Arc::new(coordinator);
            let socket = UnixListener::bind(directory.path().join("s")).unwrap();
            let (stop, stopped) = oneshot::channel();
            let server = tokio::spawn(serve(
                Arc::clone(&coordinator),
                socket,
                worker_ports,
                |stop| stop,
                async {
                    let _ = stopped.await;
                },
            ));
            Self {
                coordinator,
                directory,
                stop,
                server,
            }
        }

        pub async fn restart(self, between: impl AsyncFnOnce()) -> Self {
            self.stop.send(()).unwrap();
            self.server.await.unwrap().unwrap();
            self.coordinator.store.close().await;
            fs::remove_file(self.directory.path().join("s")).unwrap();
            between().await;
            Self::on(self.directory, Clock::system()).await
        }

        fn socket(&self) -> PathBuf {
            self.directory.path().join("s")
        }

        pub async fn host_channel(&self) -> Channel {
            Endpoint::from_shared(format!("unix://{}", self.socket().display()))
                .unwrap()
                .connect()
                .await
                .unwrap()
        }
    }

    pub fn new_worker(name: &str) -> NewWorker {
        NewWorker {
            name: name.into(),
            repository_name: Some("brig".into()),
            brig_worker_version: "0.1.0".into(),
            kit_hash: "c0ffee".into(),
        }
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
    async fn silent_connections_are_dropped_when_the_time_to_finish_is_over() {
        let served = Served::new(Clock::system()).await;
        let registered = served.coordinator.register_worker(new_worker("ada")).await;
        let port = registered.unwrap().port;
        let _silent_worker = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
        let _silent = UnixStream::connect(served.socket()).await.unwrap();
        let channel = served.host_channel().await;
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
