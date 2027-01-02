use std::io;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;

use tonic::transport;

use crate::board_listener::configured_address;
use crate::coordinator::Coordinator;
use crate::server::{Stop, serve};
use crate::socket::SocketHold;
use crate::store::Store;
use crate::{
    BoardListener, Clock, Config, ConfigError, Paths, SocketError, StoreError, VERSION_AND_COMMIT,
};

/// Why the Coordinator did not start, or stopped by itself.
#[derive(Debug, thiserror::Error)]
pub enum RunError {
    /// The configuration file was refused.
    #[error(transparent)]
    Config(#[from] ConfigError),
    /// The unix socket could not be taken.
    #[error(transparent)]
    Socket(#[from] SocketError),
    /// The database could not be opened, migrated or written to.
    #[error(transparent)]
    Store(#[from] StoreError),
    /// The board's port could not be opened, most often because another program has it.
    #[error(
        "could not listen on {address} for the board: set `board_port` in {} to use another port",
        config_file.display()
    )]
    BoardPort {
        /// The address the board was to be on.
        address: SocketAddr,
        /// The configuration file that can name another port.
        config_file: PathBuf,
        /// What the attempt ended in.
        source: io::Error,
    },
    /// The host service failed while it ran.
    #[error("the host service failed")]
    Serve(#[from] transport::Error),
}

/// Runs the Coordinator until `stop` completes. `board` serves the board on its port.
///
/// Calls in flight then get 5 seconds to finish, and every connection still open after that is
/// dropped. The changes that wait for their turn to be written get at most 5 seconds more.
pub async fn run<B: Future<Output = ()>>(
    paths: &Paths,
    clock: Clock,
    board: impl FnOnce(Arc<Coordinator>, BoardListener, Stop) -> B,
    stop: impl Future<Output = ()>,
) -> Result<(), RunError> {
    hold_and_open(paths, async |config, hold, store| {
        run_on(store, hold, paths, &config, clock, board, stop).await
    })
    .await?;
    tracing::info!("the Coordinator has stopped");
    Ok(())
}

/// Hands `act` a Coordinator that serves nobody, on a data directory no other Coordinator holds.
///
/// It is how a test reaches a state through the same functions the services call.
pub async fn with_coordinator<T>(
    paths: &Paths,
    clock: Clock,
    act: impl AsyncFnOnce(&Arc<Coordinator>) -> T,
) -> Result<T, RunError> {
    hold_and_open(paths, async |config, _, store| {
        let board = configured_address(config.board_port);
        let (coordinator, _) = Coordinator::start(store, paths, clock, config, board).await?;
        Ok(act(&Arc::new(coordinator)).await)
    })
    .await
}

async fn hold_and_open<T>(
    paths: &Paths,
    act: impl AsyncFnOnce(Config, &SocketHold, Store) -> Result<T, RunError>,
) -> Result<T, RunError> {
    let config = Config::read(paths.config_file())?;
    let hold = SocketHold::take(paths)?;
    let store = Store::open(paths).await?;
    let result = act(config, &hold, store.clone()).await;
    store.close().await;
    result
}

async fn run_on<B: Future<Output = ()>>(
    store: Store,
    hold: &SocketHold,
    paths: &Paths,
    config: &Config,
    clock: Clock,
    board: impl FnOnce(Arc<Coordinator>, BoardListener, Stop) -> B,
    stop: impl Future<Output = ()>,
) -> Result<(), RunError> {
    let board_listener = BoardListener::open(config.board_port, clock.clone())
        .await
        .map_err(|source| RunError::BoardPort {
            address: configured_address(config.board_port),
            config_file: paths.config_file().to_owned(),
            source,
        })?;
    let address = board_listener.address();
    let (coordinator, worker_ports) =
        Coordinator::start(store, paths, clock, config.clone(), address).await?;
    let coordinator = Arc::new(coordinator);
    let socket = hold.listen()?;
    let run = coordinator.record_start().await?;
    tracing::info!(
        version = VERSION_AND_COMMIT,
        socket = %paths.socket().display(),
        board = %coordinator.board_origin(),
        ?config,
        "the Coordinator is running"
    );
    let board = |stop| board(Arc::clone(&coordinator), board_listener, stop);
    let tidy_up = async {
        Box::pin(coordinator.tidy_up_after_the_last_run()).await;
        Box::pin(coordinator.tidy_up_worktrees_when_told()).await;
    };
    let served = tokio::select! {
        result = serve(Arc::clone(&coordinator), socket, worker_ports, board, stop) => result,
        never = coordinator.record_signs_of_life(run) => never,
        never = coordinator.watch_for_silence() => never,
        never = coordinator.send_alerts() => never,
        never = coordinator.tell_when_panes_are_known() => never,
        () = tidy_up => Ok(()),
        never = coordinator.tidy_up_packs_when_told() => never,
    };
    coordinator.let_the_last_alert_go().await;
    coordinator.record_stop(run).await;
    Ok(served?)
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::time::Duration;

    use jiff::Timestamp;
    use tokio::sync::oneshot;
    use tokio::task::{JoinHandle, yield_now};

    use super::*;
    use crate::server::tests::new_worker;
    use crate::store::tests::{runs, wakes};
    use crate::workers::tests::begin_and_leave;
    use crate::{Door, WorkerStanding};

    const MINUTE: Duration = Duration::from_secs(60);
    const CONFIG: &str = "board_port = \"os\"\nalert_command = []";

    struct Running {
        stop: oneshot::Sender<()>,
        coordinator: JoinHandle<Result<(), RunError>>,
    }

    impl Running {
        fn start(paths: &Paths, clock: &Clock) -> Self {
            let (stop, stopped) = oneshot::channel();
            let clock = clock.clone();
            let paths = paths.clone();
            let coordinator = tokio::spawn(async move {
                let stopped = async { drop(stopped.await) };
                Box::pin(run(&paths, clock, |_, _, stop| stop, stopped)).await
            });
            Self { stop, coordinator }
        }

        async fn until(&self, paths: &Paths, expected: &[(i64, i64)]) {
            while !paths.socket().exists() || runs(paths).await != expected {
                assert!(!self.coordinator.is_finished());
                yield_now().await;
            }
        }

        async fn until_woken(&self, paths: &Paths, expected: &[(i64, i64)]) {
            while wakes(paths).await != expected {
                assert!(!self.coordinator.is_finished());
                yield_now().await;
            }
        }

        async fn stop(self) {
            self.stop.send(()).unwrap();
            self.coordinator.await.unwrap().unwrap();
        }
    }

    #[tokio::test]
    async fn each_run_keeps_its_start_and_when_it_was_last_alive() {
        let directory = tempfile::tempdir().unwrap();
        let paths = Paths::under(directory.path());
        fs::write(paths.config_file(), CONFIG).unwrap();
        let (time, clock) = Clock::set_at(Timestamp::UNIX_EPOCH);

        let first = Running::start(&paths, &clock);
        first.until(&paths, &[(0, 0)]).await;
        time.pass(MINUTE);
        first.until(&paths, &[(0, 60_000)]).await;
        time.pass(20 * MINUTE);
        first.until(&paths, &[(0, 1_260_000)]).await;
        first.stop().await;

        time.pass(MINUTE);
        let second = Running::start(&paths, &clock);
        let started_again = [(0, 1_260_000), (1_320_000, 1_320_000)];
        second.until(&paths, &started_again).await;
        second.stop().await;
        assert_eq!(runs(&paths).await, started_again);
    }

    #[tokio::test]
    async fn a_change_that_waits_when_the_coordinator_stops_is_made_first() {
        let directory = tempfile::tempdir().unwrap();
        let paths = Paths::under(directory.path());
        let config = format!("{CONFIG}\nworker_ports = \"os\"");
        fs::write(paths.config_file(), config).unwrap();
        let (stop, stopped) = oneshot::channel::<()>();
        let (running, is_running) = oneshot::channel();
        let board = |coordinator: Arc<Coordinator>, _, stop| {
            drop(running.send(coordinator));
            stop
        };
        let stopped = async { drop(stopped.await) };
        let act = async {
            let coordinator = is_running.await.unwrap();
            let registered = coordinator.register_worker(new_worker("ada"), Door::Socket);
            let registered = registered.await.unwrap();
            let pool = coordinator.store.pool().clone();
            let holds_up_every_write = pool.begin_with("BEGIN IMMEDIATE").await.unwrap();
            begin_and_leave(&mut Box::pin(async {
                drop(
                    coordinator
                        .confirm_worker(&registered.name, Door::Socket)
                        .await,
                );
            }))
            .await;
            stop.send(()).unwrap();
            Clock::system().sleep(Duration::from_millis(200)).await;
            holds_up_every_write.rollback().await.unwrap();
        };
        let (ran, ()) = tokio::join!(run(&paths, Clock::system(), board, stopped), act);
        ran.unwrap();
        let workers = with_coordinator(&paths, Clock::system(), async |coordinator| {
            coordinator.workers().await.unwrap()
        });
        assert_eq!(workers.await.unwrap()[0].standing, WorkerStanding::Live);
    }

    #[tokio::test]
    async fn each_wake_from_sleep_is_kept_with_its_run() {
        let directory = tempfile::tempdir().unwrap();
        let paths = Paths::under(directory.path());
        fs::write(paths.config_file(), CONFIG).unwrap();
        let (time, clock) = Clock::set_at(Timestamp::UNIX_EPOCH);

        let first = Running::start(&paths, &clock);
        first.until(&paths, &[(0, 0)]).await;
        time.sleep(20 * MINUTE);
        first.until(&paths, &[(0, 1_200_000)]).await;
        first.until_woken(&paths, &[(1, 1_200_000)]).await;
        time.pass(20 * MINUTE);
        first.until(&paths, &[(0, 2_400_000)]).await;
        first.stop().await;

        time.sleep(MINUTE);
        let second = Running::start(&paths, &clock);
        let started_again = [(0, 2_400_000), (2_460_000, 2_460_000)];
        second.until(&paths, &started_again).await;
        time.sleep(MINUTE);
        let woken = [(1, 1_200_000), (2, 2_520_000)];
        second.until_woken(&paths, &woken).await;
        second.stop().await;
        assert_eq!(wakes(&paths).await, woken);
    }

    #[tokio::test]
    async fn a_stop_says_when_it_was() {
        let directory = tempfile::tempdir().unwrap();
        let paths = Paths::under(directory.path());
        fs::write(paths.config_file(), CONFIG).unwrap();
        let (time, clock) = Clock::set_at(Timestamp::UNIX_EPOCH);
        let running = Running::start(&paths, &clock);
        running.until(&paths, &[(0, 0)]).await;
        time.pass(Duration::from_secs(30));
        running.stop().await;
        assert_eq!(runs(&paths).await, [(0, 30_000)]);
    }

    #[tokio::test]
    async fn a_wake_just_before_the_stop_is_kept() {
        let directory = tempfile::tempdir().unwrap();
        let paths = Paths::under(directory.path());
        fs::write(paths.config_file(), CONFIG).unwrap();
        let (time, clock) = Clock::set_at(Timestamp::UNIX_EPOCH);
        let running = Running::start(&paths, &clock);
        running.until(&paths, &[(0, 0)]).await;
        time.sleep(Duration::from_secs(30));
        running.stop().await;
        assert_eq!(wakes(&paths).await, [(1, 30_000)]);
    }
}
