use std::env;
use std::error::Error;
use std::time::Duration;

use brig_proto::send_protocol_version;
use brig_proto::worker::worker_service_client::WorkerServiceClient;
use tonic::metadata::{Ascii, MetadataValue};
use tonic::service::Interceptor;
use tonic::service::interceptor::InterceptedService;
use tonic::transport::{Channel, Endpoint};
use tonic::{Code, Request, Status};

const CALL_LIMIT: Duration = Duration::from_secs(30);
const URL: &str = "BRIG_COORDINATOR_URL";
const TOKEN: &str = "BRIG_WORKER_TOKEN";

#[derive(Debug, thiserror::Error)]
pub enum UsageError {
    #[error("{0} is not set")]
    NotSet(&'static str),
    #[error("{URL} is not an address such as http://host.docker.internal:24800")]
    Url,
    #[error("{TOKEN} is not a token")]
    Token,
}

#[derive(Debug, thiserror::Error)]
pub enum CallError {
    #[error("could not reach the Coordinator at {url}")]
    NotReachable {
        url: String,
        source: Box<dyn Error + Send + Sync>,
    },
    #[error("refused: {kind}: {reason}")]
    Refused { kind: &'static str, reason: String },
}

pub struct Coordinator {
    endpoint: Endpoint,
    authorization: MetadataValue<Ascii>,
}

impl Coordinator {
    pub fn from_environment() -> Result<Self, UsageError> {
        let url = variable(URL)?;
        let token = variable(TOKEN)?;
        let endpoint = Endpoint::from_shared(url)
            .ok()
            .filter(|endpoint| endpoint.uri().scheme_str() == Some("http"))
            .ok_or(UsageError::Url)?
            .connect_timeout(CALL_LIMIT)
            .timeout(CALL_LIMIT);
        let mut authorization: MetadataValue<Ascii> = format!("Bearer {token}")
            .parse()
            .map_err(|_| UsageError::Token)?;
        authorization.set_sensitive(true);
        Ok(Self {
            endpoint,
            authorization,
        })
    }

    pub async fn connect(
        &self,
    ) -> Result<WorkerServiceClient<InterceptedService<Channel, impl Interceptor + use<>>>, CallError>
    {
        let channel = self
            .endpoint
            .connect()
            .await
            .map_err(|error| self.not_reachable(error))?;
        let authorization = self.authorization.clone();
        Ok(WorkerServiceClient::with_interceptor(
            channel,
            move |mut request: Request<()>| {
                let metadata = request.metadata_mut();
                metadata.insert("authorization", authorization.clone());
                send_protocol_version(request)
            },
        ))
    }

    pub fn error(&self, status: &Status) -> CallError {
        if status.source().is_some() {
            return self.not_reachable(status.message());
        }
        CallError::Refused {
            kind: kind(status.code()),
            reason: status.message().into(),
        }
    }

    fn not_reachable(&self, source: impl Into<Box<dyn Error + Send + Sync>>) -> CallError {
        CallError::NotReachable {
            url: self.endpoint.uri().to_string(),
            source: source.into(),
        }
    }
}

fn variable(name: &'static str) -> Result<String, UsageError> {
    env::var(name)
        .ok()
        .filter(|value| !value.is_empty())
        .ok_or(UsageError::NotSet(name))
}

fn kind(code: Code) -> &'static str {
    match code {
        Code::Unauthenticated => "identity",
        Code::Unimplemented => "unknown call",
        Code::FailedPrecondition => "version",
        Code::OutOfRange => "size",
        Code::InvalidArgument => "malformed",
        _ => "Coordinator's fault",
    }
}
