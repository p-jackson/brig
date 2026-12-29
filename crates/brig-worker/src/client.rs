use std::env;
use std::error::Error;
use std::time::Duration;

use brig_proto::worker::Refusal;
use brig_proto::worker::worker_service_client::WorkerServiceClient;
use brig_proto::{RefusalKind, send_protocol_version};
use tonic::metadata::{Ascii, MetadataValue};
use tonic::service::Interceptor;
use tonic::service::interceptor::InterceptedService;
use tonic::transport::{Channel, Endpoint};
use tonic::{Request, Response, Status};

const CALL_LIMIT: Duration = Duration::from_secs(30);
const URL: &str = "BRIG_COORDINATOR_URL";
const TOKEN: &str = "BRIG_WORKER_TOKEN";

pub type Client = WorkerServiceClient<InterceptedService<Channel, Headers>>;

#[derive(Debug, thiserror::Error)]
pub enum UsageError {
    #[error("{0} is not set")]
    NotSet(&'static str),
    #[error("{URL} is not an address such as http://host.docker.internal:24800")]
    Url,
    #[error("{TOKEN} is not a token")]
    Token,
    #[error("this is not a Sandbox, and the command deletes files that only a Sandbox can lose")]
    NotASandbox,
}

#[derive(Debug, thiserror::Error)]
pub enum CallError {
    #[error("could not reach the Coordinator at {url}")]
    NotReachable {
        url: String,
        source: Box<dyn Error + Send + Sync>,
    },
    #[error("refused: {kind}: {reason}")]
    Refused { kind: RefusalKind, reason: String },
}

#[derive(Clone)]
pub struct Headers {
    authorization: MetadataValue<Ascii>,
}

impl Interceptor for Headers {
    fn call(&mut self, mut request: Request<()>) -> Result<Request<()>, Status> {
        let metadata = request.metadata_mut();
        metadata.insert("authorization", self.authorization.clone());
        send_protocol_version(request)
    }
}

pub struct Coordinator {
    endpoint: Endpoint,
    headers: Headers,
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
            headers: Headers { authorization },
        })
    }

    pub async fn call<T>(
        &self,
        make: impl AsyncFnOnce(&mut Client) -> Result<Response<T>, Status>,
    ) -> Result<T, CallError> {
        let connected = self.endpoint.connect().await;
        let channel = connected.map_err(|error| self.not_reachable(error))?;
        let mut client = WorkerServiceClient::with_interceptor(channel, self.headers.clone());
        match make(&mut client).await {
            Ok(answer) => Ok(answer.into_inner()),
            Err(status) => Err(self.error(&status)),
        }
    }

    fn error(&self, status: &Status) -> CallError {
        if status.source().is_some() {
            return self.not_reachable(status.message());
        }
        match Refusal::from_status(status) {
            Some(refusal) => CallError::Refused {
                kind: refusal.reason().kind(),
                reason: refusal.to_string(),
            },
            None => CallError::Refused {
                kind: RefusalKind::without_detail(status.code()),
                reason: status.message().into(),
            },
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
