use std::error::Error;
use std::io::{self, ErrorKind};
use std::iter;
use std::time::Duration;

use brig_coordinator::Paths;
use brig_proto::host::Nothing;
use brig_proto::host::host_service_client::HostServiceClient;
use brig_proto::send_protocol_version;
use tokio::runtime::Runtime;
use tonic::service::interceptor::InterceptedService;
use tonic::transport::{Channel, Endpoint};
use tonic::{Code, Request, Response, Status, TimeoutExpired};

pub const CALL_LIMIT: Duration = Duration::from_secs(30);
pub const GIT_CALL_LIMIT: Duration = Duration::from_secs(90);
pub const WORKTREE_CALL_LIMIT: Duration = Duration::from_mins(10);

type Interceptor = fn(Request<()>) -> Result<Request<()>, Status>;
pub type Client = HostServiceClient<InterceptedService<Channel, Interceptor>>;

#[derive(Debug, thiserror::Error)]
pub enum CallError {
    #[error("the Coordinator is not running: start it with `brig coordinator run`")]
    NotRunning,
    #[error("could not reach the Coordinator")]
    NotReachable(#[source] Box<dyn Error + Send + Sync>),
    #[error("the Coordinator did not answer in time")]
    TookTooLong,
    #[error("the Coordinator refused: {0}")]
    Refused(String),
    #[error("the Coordinator refused: {0}")]
    NotFound(String),
    #[error("a message between this command and the Coordinator is too long: {0}")]
    TooLong(String),
}

impl From<Status> for CallError {
    fn from(status: Status) -> Self {
        if status.code() == Code::Cancelled && status.message() == TimeoutExpired(()).to_string() {
            Self::TookTooLong
        } else if status.source().is_some() || status.code() == Code::Unavailable {
            Self::NotReachable(status.message().into())
        } else if status.code() == Code::OutOfRange {
            Self::TooLong(status.message().into())
        } else if status.code() == Code::NotFound {
            Self::NotFound(status.message().into())
        } else if status.code() == Code::Unimplemented {
            Self::Refused("it does not know this command: restart the Coordinator".into())
        } else {
            Self::Refused(status.message().into())
        }
    }
}

pub fn call<T>(
    paths: &Paths,
    make: impl AsyncFnOnce(&mut Client) -> Result<Response<T>, Status>,
) -> Result<T, CallError> {
    call_within(CALL_LIMIT, paths, make)
}

pub fn call_within<T>(
    limit: Duration,
    paths: &Paths,
    make: impl AsyncFnOnce(&mut Client) -> Result<Response<T>, Status>,
) -> Result<T, CallError> {
    let runtime = Runtime::new().map_err(|error| CallError::NotReachable(error.into()))?;
    runtime.block_on(async {
        let mut client = connect(paths, Some(limit)).await?;
        Ok(make(&mut client).await?.into_inner())
    })
}

pub fn new_value<T, V>(
    given: Option<T>,
    something: impl FnOnce(T) -> V,
    is_cleared: bool,
    nothing: impl FnOnce(Nothing) -> V,
) -> Option<V> {
    match given {
        Some(value) => Some(something(value)),
        None => is_cleared.then(|| nothing(Nothing {})),
    }
}

pub async fn connect(paths: &Paths, limit: Option<Duration>) -> Result<Client, CallError> {
    let socket = paths.socket();
    let address = socket
        .to_str()
        .map(|socket| format!("unix://{socket}"))
        .ok_or_else(|| {
            let reason = format!("{} is not UTF-8", socket.display());
            CallError::NotReachable(reason.into())
        })?;
    let mut endpoint =
        Endpoint::from_shared(address).map_err(|error| CallError::NotReachable(error.into()))?;
    if let Some(limit) = limit {
        endpoint = endpoint.timeout(limit);
    }
    let channel = endpoint.connect().await.map_err(|error| {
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

#[cfg(test)]
mod tests {
    use std::fs;
    use std::future::pending;

    use brig_proto::host::host_service_server::{HostService, HostServiceServer};
    use brig_proto::host::{ListProjectsRequest, ListProjectsResponse};
    use tokio::net::UnixListener;
    use tokio_stream::wrappers::UnixListenerStream;
    use tonic::transport::Server;

    use super::*;

    struct NeverAnswers;

    #[tonic::async_trait]
    impl HostService for NeverAnswers {
        async fn list_projects(
            &self,
            _: Request<ListProjectsRequest>,
        ) -> Result<Response<ListProjectsResponse>, Status> {
            pending().await
        }
    }

    #[test]
    fn a_call_that_takes_too_long_says_so() {
        let home = tempfile::tempdir().unwrap();
        let paths = Paths::under(home.path());
        fs::create_dir(paths.data_directory()).unwrap();
        let runtime = Runtime::new().unwrap();
        let _context = runtime.enter();
        let listener = UnixListener::bind(paths.socket()).unwrap();
        runtime.spawn(Server::builder().serve_with_incoming(
            HostServiceServer::new(NeverAnswers),
            UnixListenerStream::new(listener),
        ));
        let limit = Duration::from_millis(50);
        let answer = call_within(limit, &paths, async |client| {
            client.list_projects(ListProjectsRequest {}).await
        });
        assert!(matches!(answer, Err(CallError::TookTooLong)), "{answer:?}");
    }
}
