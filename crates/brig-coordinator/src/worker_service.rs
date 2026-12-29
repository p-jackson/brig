use brig_proto::worker::worker_service_server::{WorkerService, WorkerServiceServer};
use brig_proto::worker::{HelloRequest, HelloResponse};
use tonic::{Request, Response, Status};

use crate::gate::Gate;
use crate::worker_port::WorkerPort;

pub struct Caller {
    worker_name: String,
    repository_name: Option<String>,
}

#[tonic::async_trait]
#[deny(clippy::missing_trait_methods)]
impl WorkerService for Caller {
    async fn hello(&self, _: Request<HelloRequest>) -> Result<Response<HelloResponse>, Status> {
        Ok(Response::new(HelloResponse {
            worker_name: self.worker_name.clone(),
            repository_name: self.repository_name.clone(),
        }))
    }
}

pub fn worker_service(port: &WorkerPort) -> Gate<WorkerServiceServer<Caller>> {
    let caller = Caller {
        worker_name: port.worker_name.clone(),
        repository_name: port.repository_name.clone(),
    };
    Gate::new(port.token_hash.clone(), WorkerServiceServer::new(caller))
}

#[cfg(test)]
mod tests {
    use std::error::Error;

    use brig_proto::host::GetStatusResponse;
    use brig_proto::{PROTOCOL_VERSION, PROTOCOL_VERSION_HEADER};
    use tonic::Code;
    use tonic::client::Grpc;
    use tonic::codegen::http::uri::PathAndQuery;
    use tonic::metadata::MetadataMap;
    use tonic::transport::{Channel, Endpoint};
    use tonic_prost::ProstCodec;

    use super::*;
    use crate::server::tests::{Served, new_worker};
    use crate::{Clock, Registration};

    const HELLO: &str = "/brig.worker.v1.WorkerService/Hello";
    const NO_SUCH_METHOD: &str = "/brig.worker.v1.WorkerService/Goodbye";
    const NO_SUCH_SERVICE: &str = "/nowhere";
    const GET_STATUS: &str = "/brig.host.v1.HostService/GetStatus";

    async fn channel(port: u16) -> Channel {
        Endpoint::from_shared(format!("http://127.0.0.1:{port}"))
            .unwrap()
            .connect()
            .await
            .unwrap()
    }

    fn headers(authorizations: &[String], version: Option<u32>) -> MetadataMap {
        let mut headers = MetadataMap::new();
        for authorization in authorizations {
            headers.append("authorization", authorization.parse().unwrap());
        }
        if let Some(version) = version {
            headers.insert(PROTOCOL_VERSION_HEADER, version.into());
        }
        headers
    }

    fn bearer(registration: &Registration) -> String {
        format!("Bearer {}", registration.token.as_str())
    }

    async fn call<A: prost::Message + Default + Send + Sync + 'static>(
        channel: &Channel,
        path: &'static str,
        headers: MetadataMap,
    ) -> Result<A, Status> {
        let mut request = Request::new(HelloRequest {});
        *request.metadata_mut() = headers;
        let mut client = Grpc::new(channel.clone());
        client.ready().await.unwrap();
        client
            .unary(
                request,
                PathAndQuery::from_static(path),
                ProstCodec::<HelloRequest, A>::default(),
            )
            .await
            .map(Response::into_inner)
    }

    async fn hello(registration: &Registration) -> HelloResponse {
        let headers = headers(&[bearer(registration)], Some(PROTOCOL_VERSION));
        call(&channel(registration.port).await, HELLO, headers)
            .await
            .unwrap()
    }

    async fn refusal(
        channel: &Channel,
        path: &'static str,
        headers: MetadataMap,
    ) -> (Code, String) {
        let refusal = call::<HelloResponse>(channel, path, headers)
            .await
            .unwrap_err();
        assert!(refusal.source().is_none(), "{refusal:?}");
        (refusal.code(), refusal.message().to_owned())
    }

    #[tokio::test]
    async fn a_worker_registered_while_it_runs_is_answered_with_its_name_and_repository() {
        let served = Served::new(Clock::system()).await;
        let coordinator = &served.coordinator;
        let ada = coordinator
            .register_worker(new_worker("ada"))
            .await
            .unwrap();
        let mut without_a_repository = new_worker("grace");
        without_a_repository.repository_name = None;
        let grace = coordinator
            .register_worker(without_a_repository)
            .await
            .unwrap();
        let pending = hello(&ada).await;
        assert_eq!(pending.worker_name, "ada");
        assert_eq!(pending.repository_name.as_deref(), Some("brig"));
        coordinator.confirm_worker("ada").await.unwrap();
        assert_eq!(hello(&ada).await, pending);
        assert_eq!(hello(&grace).await.worker_name, "grace");
        assert_eq!(hello(&grace).await.repository_name, None);
    }

    #[tokio::test]
    async fn without_the_ports_own_token_every_path_gets_the_same_answer() {
        let served = Served::new(Clock::system()).await;
        let coordinator = &served.coordinator;
        let ada = coordinator
            .register_worker(new_worker("ada"))
            .await
            .unwrap();
        let grace = coordinator
            .register_worker(new_worker("grace"))
            .await
            .unwrap();
        let channel = channel(ada.port).await;
        let expected = (
            Code::Unauthenticated,
            "this port needs the token of the Worker it belongs to".to_owned(),
        );
        for authorizations in [
            vec![],
            vec![String::new()],
            vec!["Bearer ".into()],
            vec![format!("Bearer {}", "0".repeat(64))],
            vec![ada.token.as_str().to_owned()],
            vec![bearer(&grace)],
            vec![bearer(&ada), bearer(&ada)],
        ] {
            for path in [HELLO, NO_SUCH_METHOD, NO_SUCH_SERVICE, GET_STATUS] {
                for version in [Some(PROTOCOL_VERSION), None] {
                    let headers = headers(&authorizations, version);
                    let refusal = refusal(&channel, path, headers).await;
                    assert_eq!(refusal, expected, "{path} {authorizations:?}");
                }
            }
        }
    }

    #[tokio::test]
    async fn the_protocol_version_is_checked_after_the_token_and_the_route() {
        let served = Served::new(Clock::system()).await;
        let coordinator = &served.coordinator;
        let ada = coordinator
            .register_worker(new_worker("ada"))
            .await
            .unwrap();
        let channel = channel(ada.port).await;
        for version in [None, Some(PROTOCOL_VERSION + 1)] {
            let headers = headers(&[bearer(&ada)], version);
            let (code, reason) = refusal(&channel, HELLO, headers.clone()).await;
            assert_eq!(code, Code::FailedPrecondition);
            assert!(reason.ends_with("the Worker must be recreated"), "{reason}");
            for path in [NO_SUCH_METHOD, NO_SUCH_SERVICE, GET_STATUS] {
                let (code, _) = refusal(&channel, path, headers.clone()).await;
                assert_eq!(code, Code::Unimplemented, "{path}");
            }
        }
    }

    #[tokio::test]
    async fn a_host_method_is_not_served_on_a_worker_port() {
        let served = Served::new(Clock::system()).await;
        let coordinator = &served.coordinator;
        let ada = coordinator
            .register_worker(new_worker("ada"))
            .await
            .unwrap();
        let headers = headers(&[bearer(&ada)], Some(PROTOCOL_VERSION));
        let refusal =
            call::<GetStatusResponse>(&channel(ada.port).await, GET_STATUS, headers).await;
        assert_eq!(refusal.unwrap_err().code(), Code::Unimplemented);
    }

    #[tokio::test]
    async fn a_worker_keeps_its_port_and_token_over_a_restart() {
        let served = Served::new(Clock::system()).await;
        let coordinator = &served.coordinator;
        let ada = coordinator
            .register_worker(new_worker("ada"))
            .await
            .unwrap();
        let _served = served.restart(async || {}).await;
        assert_eq!(hello(&ada).await.worker_name, "ada");
    }
}
