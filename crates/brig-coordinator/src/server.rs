use std::convert::Infallible;
use std::io;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use brig_proto::worker::RefusalReason;
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::net::UnixListener;
use tokio::sync::mpsc::UnboundedReceiver;
use tokio::sync::watch;
use tokio::task::{JoinError, JoinSet};
use tokio_stream::wrappers::UnixListenerStream;
use tokio_stream::{Stream, StreamExt};
use tonic::Status;
use tonic::body::Body;
use tonic::codegen::Service;
use tonic::codegen::http::{Request, Response};
use tonic::transport;
use tonic::transport::server::{Connected, TcpIncoming};

use crate::Clock;
use crate::connection::{Admission, http2_server};
use crate::coordinator::Coordinator;
use crate::host_service::host_service;
use crate::refusals::Recorder;
use crate::worker_port::OpenPort;
use crate::worker_service::worker_service;

const TIME_TO_FINISH: Duration = Duration::from_secs(5);
const TIME_FOR_THE_LAST_WRITE: Duration = Duration::from_secs(1);
pub const PAUSE_AFTER_FAILED_ACCEPT: Duration = Duration::from_secs(1);

/// Completes when the Coordinator is told to stop.
pub type Stop = Pin<Box<dyn Future<Output = ()> + Send>>;

pub async fn serve<B: Future<Output = ()>>(
    coordinator: Arc<Coordinator>,
    socket: UnixListener,
    worker_ports: UnboundedReceiver<OpenPort>,
    board: impl FnOnce(Stop) -> B,
    stop: impl Future<Output = ()>,
) -> Result<(), transport::Error> {
    let clock = coordinator.clock.clone();
    let (running, stopped) = watch::channel(());
    let (connected, cut) = watch::channel(());
    let listeners = Listeners {
        clock: clock.clone(),
        stopped: stopped.clone(),
        cut,
    };
    let host = listeners.clone().serve(
        host_service(Arc::clone(&coordinator), listeners.stopped.clone()),
        UnixListenerStream::new(socket),
        None,
    );
    let board = board(Box::pin(wait_for(stopped)));
    let board = async {
        board.await;
        Ok(())
    };
    let workers = async {
        serve_worker_ports(Arc::clone(&coordinator), worker_ports, listeners).await;
        Ok(())
    };
    let deadline = async {
        stop.await;
        tracing::info!("the Coordinator is stopping");
        drop(running);
        clock.sleep(TIME_TO_FINISH).await;
    };
    let result = tokio::select! {
        result = async { tokio::try_join!(host, workers, board) } => result.map(|_| ()),
        () = deadline => {
            tracing::warn!("dropped the connections that were still open");
            Ok(())
        }
        never = coordinator.keep_writing_refusals() => never,
    };
    drop(connected);
    tokio::select! {
        () = coordinator.write_refusals_or_log() => {}
        () = clock.sleep(TIME_FOR_THE_LAST_WRITE) => {
            tracing::warn!("stopped before the last of what was refused was written");
        }
    }
    result
}

#[derive(Clone)]
struct Listeners {
    clock: Clock,
    stopped: watch::Receiver<()>,
    cut: watch::Receiver<()>,
}

impl Listeners {
    async fn serve<S, C>(
        self,
        service: S,
        connections: impl Stream<Item = io::Result<C>>,
        recorder: Option<Recorder>,
    ) -> Result<(), transport::Error>
    where
        S: Service<Request<Body>, Response = Response<Body>, Error = Infallible>,
        S: Clone + Send + 'static,
        S::Future: Send,
        C: AsyncRead + AsyncWrite + Connected + Unpin + Send + 'static,
    {
        let admission = Admission::new(recorder, self.clock.clone(), self.cut);
        let admitted =
            pause_after_failures(connections, self.clock).filter_map(move |connection| {
                match connection {
                    Ok(io) => admission.admit(io).map(Ok),
                    Err(error) => Some(Err(error)),
                }
            });
        http2_server()
            .serve_with_incoming_shutdown(service, admitted, wait_for(self.stopped))
            .await
    }
}

async fn serve_worker_ports(
    coordinator: Arc<Coordinator>,
    mut ports: UnboundedReceiver<OpenPort>,
    listeners: Listeners,
) {
    let mut servers = JoinSet::new();
    let mut stop = std::pin::pin!(wait_for(listeners.stopped.clone()));
    loop {
        tokio::select! {
            () = &mut stop => break,
            Some(port) = ports.recv() => {
                let coordinator = Arc::clone(&coordinator);
                servers.spawn(serve_worker_port(coordinator, port, listeners.clone()));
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
    OpenPort { port, mut closing }: OpenPort,
    listeners: Listeners,
) -> Result<(), transport::Error> {
    let (_connected, cut) = watch::channel(());
    let listeners = Listeners { cut, ..listeners };
    let recorder = Recorder::new(Arc::clone(&coordinator), port.worker);
    let service = worker_service(coordinator, &port, listeners.stopped.clone());
    let connections = TcpIncoming::from(port.listener).with_nodelay(Some(true));
    tokio::select! {
        result = listeners.serve(service, connections, Some(recorder)) => result,
        _ = closing.changed() => Ok(()),
    }
}

pub async fn hold<T>(
    stopped: watch::Receiver<()>,
    answer: impl Future<Output = T>,
) -> Result<T, Status> {
    tokio::select! {
        biased;
        answer = answer => Ok(answer),
        () = wait_for(stopped) => Err(RefusalReason::Stopping.status()),
    }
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
    use std::future::{pending, ready};
    use std::path::PathBuf;

    use brig_domain::{GitHubRepository, NewWorker, RefusalRowKind, RepositoryName};
    use brig_proto::host::host_service_client::HostServiceClient;
    use brig_proto::host::{AddRepositoryRequest, GetStatusRequest};
    use brig_proto::send_protocol_version;
    use brig_proto::worker::worker_service_client::WorkerServiceClient;
    use brig_proto::worker::worker_service_server::{WorkerService, WorkerServiceServer};
    use brig_proto::worker::{HelloRequest, HelloResponse, Refusal};
    use tempfile::TempDir;
    use tokio::io::AsyncReadExt;
    use tokio::net::{TcpListener, TcpStream, UnixStream};
    use tokio::sync::{Notify, oneshot};
    use tokio::task::JoinHandle;
    use tokio::time::{Instant, pause, timeout};
    use tonic::Code;
    use tonic::transport::{Channel, Endpoint};

    use super::*;
    use crate::board_listener::configured_address;
    use crate::checkout::Checkout;
    use crate::refusals::Detail;
    use crate::store::Store;
    use crate::{Config, Door, Paths, WorkerPorts};

    pub struct Served {
        pub coordinator: Arc<Coordinator>,
        directory: TempDir,
        stop: oneshot::Sender<()>,
        server: JoinHandle<Result<(), transport::Error>>,
    }

    impl Served {
        pub async fn new(clock: Clock) -> Self {
            Self::configured(clock, Config::default()).await
        }

        pub async fn configured(clock: Clock, config: Config) -> Self {
            let directory = tempfile::tempdir().unwrap();
            fs::create_dir(Paths::under(directory.path()).data_directory()).unwrap();
            Self::on(directory, clock, config).await
        }

        async fn on(directory: TempDir, clock: Clock, config: Config) -> Self {
            let is_default = config.alert_command == Config::default().alert_command;
            let config = Config {
                worker_ports: WorkerPorts::OperatingSystem,
                alert_command: config.alert_command.filter(|_| !is_default),
                ..config
            };
            let board = configured_address(config.board_port);
            let paths = Paths::under(directory.path());
            let store = Store::open(&paths).await.unwrap();
            let (coordinator, worker_ports) =
                Coordinator::start(store, &paths, clock, config, board)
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
            self.restart_with(Clock::system(), between).await
        }

        pub async fn restart_with(self, clock: Clock, between: impl AsyncFnOnce()) -> Self {
            self.stop.send(()).unwrap();
            self.server.await.unwrap().unwrap();
            self.coordinator.store.close().await;
            fs::remove_file(self.directory.path().join("s")).unwrap();
            between().await;
            let config = self.coordinator.config.clone();
            Self::on(self.directory, clock, config).await
        }

        pub fn socket(&self) -> PathBuf {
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

    pub async fn register_repository(coordinator: &Coordinator, name: &str) -> RepositoryName {
        let request = AddRepositoryRequest {
            name: name.into(),
            path: "/srv/checkout".into(),
            ..Default::default()
        };
        let repository = request.try_into().unwrap();
        let checkout = Checkout {
            path: "/srv/checkout".into(),
            github: Some(GitHubRepository {
                owner: "ada".into(),
                name: name.into(),
            }),
        };
        let at = coordinator.clock.now();
        coordinator
            .store
            .add_repository(&repository, &checkout, at, Door::Socket)
            .await
            .unwrap();
        repository.name
    }

    pub fn new_worker(name: &str) -> NewWorker {
        NewWorker {
            name: Some(name.parse().unwrap()),
            repository: None,
            brig_worker_version: "0.1.0".into(),
            kit_hash: "c0ffee".into(),
            kits: Vec::new(),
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
        let registered = served
            .coordinator
            .register_worker(new_worker("ada"), Door::Socket)
            .await;
        let port = registered.unwrap().port;
        let silent_worker = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
        let silent = UnixStream::connect(served.socket()).await.unwrap();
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
        assert!(asked.elapsed() < TIME_TO_FINISH * 2);
        assert_closes(silent_worker).await;
        assert_closes(silent).await;
    }

    #[tokio::test]
    async fn a_database_that_is_held_up_does_not_keep_the_coordinator_from_stopping() {
        let served = Served::new(Clock::system()).await;
        let registered = served
            .coordinator
            .register_worker(new_worker("ada"), Door::Socket)
            .await;
        let port = registered.unwrap().port;
        let silent_worker = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
        served.host_channel().await;
        let pool = served.coordinator.store.pool();
        let holds_up_every_write = pool.begin_with("BEGIN IMMEDIATE").await.unwrap();
        Recorder::new(Arc::clone(&served.coordinator), 1)
            .record(RefusalRowKind::Identity, Detail::default());
        pause();
        let asked = Instant::now();
        served.stop.send(()).unwrap();
        served.server.await.unwrap().unwrap();
        let at_the_latest = TIME_TO_FINISH + TIME_FOR_THE_LAST_WRITE;
        assert!(asked.elapsed() <= at_the_latest + Duration::from_millis(100));
        assert_closes(silent_worker).await;
        holds_up_every_write.rollback().await.unwrap();
    }

    async fn assert_closes(mut connection: impl AsyncRead + Unpin) {
        let mut left = Vec::new();
        let mut closed = std::pin::pin!(connection.read_to_end(&mut left));
        let (paused_at, asked) = (Instant::now(), std::time::Instant::now());
        loop {
            tokio::select! {
                biased;
                _ = &mut closed => break,
                () = tokio::task::yield_now() => {}
            }
            assert!(asked.elapsed() < Duration::from_secs(20), "it stays open");
        }
        assert_eq!(paused_at.elapsed(), Duration::ZERO);
    }

    #[tokio::test]
    async fn a_held_call_gets_its_answer_or_is_told_to_try_again() {
        let (running, stopped) = watch::channel(());
        assert_eq!(hold(stopped.clone(), ready(1)).await.unwrap(), 1);
        let held = tokio::spawn(hold(stopped.clone(), pending::<()>()));
        tokio::task::yield_now().await;
        assert!(!held.is_finished());
        drop(running);
        let refusal = held.await.unwrap().unwrap_err();
        assert_eq!(refusal.code(), Code::Unavailable);
        assert_eq!(hold(stopped, ready(2)).await.unwrap(), 2);
    }

    #[derive(Clone)]
    struct Holds {
        stopped: watch::Receiver<()>,
        is_held: Arc<Notify>,
    }

    #[tonic::async_trait]
    impl WorkerService for Holds {
        async fn hello(
            &self,
            _: tonic::Request<HelloRequest>,
        ) -> Result<tonic::Response<HelloResponse>, Status> {
            self.is_held.notify_one();
            hold(self.stopped.clone(), pending()).await?
        }
    }

    #[tokio::test]
    async fn a_held_call_is_answered_over_its_connection_when_the_coordinator_stops() {
        let (running, stopped) = watch::channel(());
        let (_connected, cut) = watch::channel(());
        let is_held = Arc::new(Notify::new());
        let service = WorkerServiceServer::new(Holds {
            stopped: stopped.clone(),
            is_held: Arc::clone(&is_held),
        });
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let listeners = Listeners {
            clock: Clock::system(),
            stopped,
            cut,
        };
        let server = tokio::spawn(listeners.serve(service, TcpIncoming::from(listener), None));
        let channel = Endpoint::from_shared(url).unwrap().connect().await.unwrap();
        let mut client = WorkerServiceClient::new(channel);
        let call = tokio::spawn(async move { client.hello(HelloRequest {}).await });
        is_held.notified().await;

        let asked = Instant::now();
        drop(running);
        let refusal = call.await.unwrap().unwrap_err();
        assert_eq!(refusal.code(), Code::Unavailable);
        let detail = Refusal::from_status(&refusal).unwrap();
        assert_eq!(detail.reason(), RefusalReason::Stopping);
        server.await.unwrap().unwrap();
        assert!(asked.elapsed() < TIME_TO_FINISH);
    }
}
