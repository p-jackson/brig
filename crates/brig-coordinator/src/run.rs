use tonic::transport;

use crate::host_service::serve;
use crate::socket::SocketHold;
use crate::{Config, ConfigError, Paths, SocketError, VERSION_AND_COMMIT};

/// Why the Coordinator did not start, or stopped by itself.
#[derive(Debug, thiserror::Error)]
pub enum RunError {
    /// The configuration file was refused.
    #[error(transparent)]
    Config(#[from] ConfigError),
    /// The unix socket could not be taken.
    #[error(transparent)]
    Socket(#[from] SocketError),
    /// The host service failed while it ran.
    #[error("the host service failed")]
    Serve(#[from] transport::Error),
}

/// Runs the Coordinator until `stop` completes.
///
/// Calls in flight then get 5 seconds to finish, and every connection still open after that is
/// dropped.
pub async fn run(paths: &Paths, stop: impl Future<Output = ()>) -> Result<(), RunError> {
    let config = Config::read(paths.config_file())?;
    let hold = SocketHold::take(paths)?;
    let listener = hold.listen()?;
    tracing::info!(
        version = VERSION_AND_COMMIT,
        socket = %paths.socket().display(),
        ?config,
        "the Coordinator is running"
    );
    serve(listener, stop).await?;
    drop(hold);
    tracing::info!("the Coordinator has stopped");
    Ok(())
}
