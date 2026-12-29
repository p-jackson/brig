use std::sync::Arc;

use tonic::transport;

use crate::coordinator::Coordinator;
use crate::server::serve;
use crate::socket::SocketHold;
use crate::store::Store;
use crate::{Clock, Config, ConfigError, Paths, SocketError, StoreError, VERSION_AND_COMMIT};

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
    /// The host service failed while it ran.
    #[error("the host service failed")]
    Serve(#[from] transport::Error),
}

/// Runs the Coordinator until `stop` completes.
///
/// Calls in flight then get 5 seconds to finish, and every connection still open after that is
/// dropped.
pub async fn run(
    paths: &Paths,
    clock: Clock,
    stop: impl Future<Output = ()>,
) -> Result<(), RunError> {
    hold_and_open(paths, async |config, hold, store| {
        run_on(store, hold, paths, &config, clock, stop).await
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
    act: impl AsyncFnOnce(&Coordinator) -> T,
) -> Result<T, RunError> {
    hold_and_open(paths, async |config, _, store| {
        let (coordinator, _) = Coordinator::start(store, clock, config.worker_ports).await?;
        Ok(act(&coordinator).await)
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

async fn run_on(
    store: Store,
    hold: &SocketHold,
    paths: &Paths,
    config: &Config,
    clock: Clock,
    stop: impl Future<Output = ()>,
) -> Result<(), RunError> {
    let (coordinator, worker_ports) =
        Coordinator::start(store, clock, config.worker_ports.clone()).await?;
    let coordinator = Arc::new(coordinator);
    let socket = hold.listen()?;
    let run = coordinator.record_start().await?;
    tracing::info!(
        version = VERSION_AND_COMMIT,
        socket = %paths.socket().display(),
        ?config,
        "the Coordinator is running"
    );
    tokio::select! {
        result = serve(Arc::clone(&coordinator), socket, worker_ports, stop) => result?,
        never = coordinator.record_signs_of_life(run) => never,
    }
    Ok(())
}

#[cfg(test)]
mod tests {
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
                run(&paths, clock, async {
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
