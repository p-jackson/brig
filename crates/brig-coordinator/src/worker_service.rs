use brig_proto::worker::worker_service_server::{WorkerService, WorkerServiceServer};
use brig_proto::worker::{HelloRequest, HelloResponse};
use tonic::{Request, Response, Status};

use crate::gate::{Check, Gate, worker_check};
use crate::worker_port::WorkerPort;

const LONGEST_MESSAGE: usize = 64 * 1024;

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

pub fn worker_service(port: &WorkerPort) -> Gate<WorkerServiceServer<Caller>, impl Check + use<>> {
    let caller = Caller {
        worker_name: port.worker_name.clone(),
        repository_name: port.repository_name.clone(),
    };
    let service = WorkerServiceServer::new(caller).max_decoding_message_size(LONGEST_MESSAGE);
    Gate::new(service, worker_check(port.token_hash.clone()))
}

#[cfg(test)]
mod tests {
    use std::error::Error;
    use std::future::poll_fn;

    use brig_proto::RefusalKind;
    use brig_proto::host::GetStatusResponse;
    use brig_proto::worker::{Refusal, RefusalReason};
    use brig_proto::{PROTOCOL_VERSION, PROTOCOL_VERSION_HEADER};
    use tonic::Code;
    use tonic::body::Body;
    use tonic::client::Grpc;
    use tonic::codegen::http::uri::PathAndQuery;
    use tonic::codegen::{Service, http};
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
            let refused = call::<HelloResponse>(&channel, HELLO, headers.clone()).await;
            let refused = refused.unwrap_err();
            assert_eq!(refused.code(), Code::FailedPrecondition);
            let detail = Refusal::from_status(&refused).unwrap();
            assert_eq!(detail, RefusalReason::Version.into());
            let reason = detail.to_string();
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

    const MESSAGE_CAP: usize = 64 * 1024;

    #[derive(Clone)]
    struct Sent {
        authorization: String,
        path: &'static str,
        version: u32,
        method: &'static str,
        content_type: &'static str,
        encoding: Option<&'static str>,
        body: String,
    }

    impl Sent {
        fn hello(registration: &Registration) -> Self {
            Self {
                authorization: bearer(registration),
                path: HELLO,
                version: PROTOCOL_VERSION,
                method: "POST",
                content_type: "application/grpc",
                encoding: None,
                body: framed(""),
            }
        }

        async fn answer(self, port: u16) -> Status {
            let mut request = http::Request::builder()
                .method(self.method)
                .uri(self.path)
                .header("authorization", self.authorization)
                .header("content-type", self.content_type)
                .header(PROTOCOL_VERSION_HEADER, self.version);
            if let Some(encoding) = self.encoding {
                request = request.header("grpc-encoding", encoding);
            }
            let request = request.body(Body::new(self.body)).unwrap();
            let mut channel = channel(port).await;
            poll_fn(|context| channel.poll_ready(context))
                .await
                .unwrap();
            let answer = channel.call(request).await.unwrap();
            assert_eq!(answer.status(), http::StatusCode::OK);
            Status::from_header_map(answer.headers()).unwrap_or_else(|| Status::ok(""))
        }
    }

    fn framed(message: &str) -> String {
        let length = u32::try_from(message.len()).unwrap().to_be_bytes();
        let header = String::from_utf8([&[0], &length[..]].concat()).unwrap();
        header + message
    }

    fn told(status: &Status) -> (RefusalKind, Option<RefusalReason>) {
        let reason = Refusal::from_status(status).map(|refusal| refusal.reason());
        assert_eq!(status.details().is_empty(), reason.is_none());
        (RefusalKind::without_detail(status.code()), reason)
    }

    #[tokio::test]
    async fn the_first_check_that_fails_answers() {
        let served = Served::new(Clock::system()).await;
        let ada = served.coordinator.register_worker(new_worker("ada")).await;
        let ada = ada.unwrap();
        let mut sent = Sent {
            authorization: "Bearer guess".into(),
            path: NO_SUCH_METHOD,
            version: PROTOCOL_VERSION + 1,
            method: "GET",
            content_type: "text/plain",
            encoding: None,
            body: framed(&"x".repeat(MESSAGE_CAP + 1)),
        };
        let identity = (RefusalKind::Identity, None);
        assert_eq!(told(&sent.clone().answer(ada.port).await), identity);

        sent.authorization = bearer(&ada);
        let unknown_call = (RefusalKind::UnknownCall, None);
        assert_eq!(told(&sent.clone().answer(ada.port).await), unknown_call);

        sent.path = HELLO;
        let version = (RefusalKind::Version, Some(RefusalReason::Version));
        assert_eq!(told(&sent.clone().answer(ada.port).await), version);

        sent.version = PROTOCOL_VERSION;
        let not_grpc = (RefusalKind::Malformed, Some(RefusalReason::NotGrpc));
        assert_eq!(told(&sent.clone().answer(ada.port).await), not_grpc);
        sent.method = "POST";
        assert_eq!(told(&sent.clone().answer(ada.port).await), not_grpc);

        sent.content_type = "application/grpc";
        let size = (RefusalKind::Size, None);
        assert_eq!(told(&sent.clone().answer(ada.port).await), size);

        sent.body = framed(&"\x07".repeat(MESSAGE_CAP));
        let not_protobuf = (RefusalKind::Malformed, Some(RefusalReason::NotProtobuf));
        assert_eq!(told(&sent.clone().answer(ada.port).await), not_protobuf);

        let unknown_field = "\x78\x01";
        sent.body = framed(unknown_field);
        let not_canonical = (RefusalKind::Malformed, Some(RefusalReason::NotCanonical));
        assert_eq!(told(&sent.answer(ada.port).await), not_canonical);
    }

    #[tokio::test]
    async fn only_a_grpc_call_with_one_whole_uncompressed_message_is_taken() {
        let served = Served::new(Clock::system()).await;
        let ada = served.coordinator.register_worker(new_worker("ada")).await;
        let ada = ada.unwrap();
        for content_type in ["application/grpc", "application/grpc+proto"] {
            let mut sent = Sent::hello(&ada);
            sent.content_type = content_type;
            assert_eq!(sent.answer(ada.port).await.code(), Code::Ok);
        }
        let not_grpc = (RefusalKind::Malformed, Some(RefusalReason::NotGrpc));
        for content_type in ["", "application/grpc-web", "application/grpc+json"] {
            let mut sent = Sent::hello(&ada);
            sent.content_type = content_type;
            let answer = sent.answer(ada.port).await;
            assert_eq!(told(&answer), not_grpc, "{content_type}");
        }
        for method in ["GET", "PUT", "OPTIONS"] {
            let mut sent = Sent::hello(&ada);
            sent.method = method;
            assert_eq!(told(&sent.answer(ada.port).await), not_grpc, "{method}");
        }
        let mut compressed = Sent::hello(&ada);
        compressed.encoding = Some("gzip");
        let unknown_call = (RefusalKind::UnknownCall, None);
        assert_eq!(told(&compressed.answer(ada.port).await), unknown_call);

        let not_one_message = (RefusalKind::Malformed, Some(RefusalReason::NotOneMessage));
        for body in [
            String::new(),
            "\0\0\0".into(),
            "\0\0\0\0\x05x".into(),
            "\x01\0\0\0\0".into(),
            "\x07\0\0\0\0".into(),
            framed("").repeat(2),
        ] {
            let mut sent = Sent::hello(&ada);
            sent.body.clone_from(&body);
            let answer = sent.answer(ada.port).await;
            assert_eq!(told(&answer), not_one_message, "{body:?}");
        }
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
