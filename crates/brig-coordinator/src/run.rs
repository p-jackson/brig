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
/// dropped.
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
        let (coordinator, _) = Coordinator::start(store, clock, config, board).await?;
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
        Coordinator::start(store, clock, config.clone(), address).await?;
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
    tokio::select! {
        result = serve(Arc::clone(&coordinator), socket, worker_ports, board, stop) => result?,
        never = coordinator.record_signs_of_life(run) => never,
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::time::Duration;

    use jiff::Timestamp;
    use tokio::sync::{oneshot, watch};
    use tokio::task::{JoinHandle, yield_now};

    use super::*;
    use crate::store::tests::runs;

    const MINUTE: Duration = Duration::from_secs(60);

    struct Running {
        stop: oneshot::Sender<()>,
        coordinator: JoinHandle<Result<(), RunError>>,
    }

    impl Running {
        fn start(paths: &Paths, time: &watch::Sender<Timestamp>) -> Self {
            let (stop, stopped) = oneshot::channel();
            let clock = Clock::set_by(time.subscribe());
            let paths = paths.clone();
            let coordinator = tokio::spawn(async move {
                run(&paths, clock, |_, _, stop| stop, async {
                    let _ = stopped.await;
                })
                .await
            });
            Self { stop, coordinator }
        }

        async fn until(&self, paths: &Paths, expected: &[(i64, i64)]) {
            while !paths.socket().exists() || runs(paths).await != expected {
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
        fs::write(paths.config_file(), "board_port = \"os\"").unwrap();
        let (time, _) = watch::channel(Timestamp::UNIX_EPOCH);

        let first = Running::start(&paths, &time);
        first.until(&paths, &[(0, 0)]).await;
        time.send_modify(|now| *now += MINUTE);
        first.until(&paths, &[(0, 60_000)]).await;
        time.send_modify(|now| *now += 20 * MINUTE);
        first.until(&paths, &[(0, 1_260_000)]).await;
        first.stop().await;

        time.send_modify(|now| *now += MINUTE);
        let second = Running::start(&paths, &time);
        let started_again = [(0, 1_260_000), (1_320_000, 1_320_000)];
        second.until(&paths, &started_again).await;
        second.stop().await;
        assert_eq!(runs(&paths).await, started_again);
    }
}
