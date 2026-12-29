use std::error::Error;
use std::io::{self, ErrorKind};
use std::iter;
use std::time::Duration;

use brig_coordinator::Paths;
use brig_proto::host::host_service_client::HostServiceClient;
use brig_proto::send_protocol_version;
use tonic::service::interceptor::InterceptedService;
use tonic::transport::{Channel, Endpoint};
use tonic::{Request, Status};

const CALL_LIMIT: Duration = Duration::from_secs(30);

type Interceptor = fn(Request<()>) -> Result<Request<()>, Status>;
type Client = HostServiceClient<InterceptedService<Channel, Interceptor>>;

#[derive(Debug, thiserror::Error)]
pub enum CallError {
    #[error("the Coordinator is not running: start it with `brig coordinator run`")]
    NotRunning,
    #[error("could not reach the Coordinator")]
    NotReachable(#[source] Box<dyn Error + Send + Sync>),
    #[error("the Coordinator refused: {0}")]
    Refused(String),
}

impl From<Status> for CallError {
    fn from(status: Status) -> Self {
        if status.source().is_some() {
            Self::NotReachable(status.message().into())
        } else {
            Self::Refused(status.message().into())
        }
    }
}

pub async fn connect(paths: &Paths) -> Result<Client, CallError> {
    let socket = paths.socket();
    let address = socket
        .to_str()
        .map(|socket| format!("unix://{socket}"))
        .ok_or_else(|| {
            let reason = format!("{} is not UTF-8", socket.display());
            CallError::NotReachable(reason.into())
        })?;
    let channel = Endpoint::from_shared(address)
        .map_err(|error| CallError::NotReachable(error.into()))?
        .timeout(CALL_LIMIT)
        .connect()
        .await
        .map_err(|error| {
            if nothing_listens(&error) {
                CallError::NotRunning
            } else {
                CallError::NotReachable(error.into())
            }
        })?;
    Ok(HostServiceClient::with_interceptor(
        channel,
        send_protocol_version as Interceptor,
    ))
}

fn nothing_listens(error: &(dyn Error + 'static)) -> bool {
    iter::successors(Some(error), |&error| error.source())
        .filter_map(|error| error.downcast_ref::<io::Error>())
        .any(|error| {
            matches!(
                error.kind(),
                ErrorKind::NotFound | ErrorKind::ConnectionRefused
            )
        })
}
