use std::sync::Arc;

use brig_proto::host::host_service_server::{HostService, HostServiceServer};
use brig_proto::host::{GetStatusRequest, GetStatusResponse};
use brig_proto::{PROTOCOL_VERSION, has_supported_protocol_version};
use tonic::service::interceptor::InterceptedService;
use tonic::{Request, Response, Status};

use crate::coordinator::Coordinator;

type Check = fn(Request<()>) -> Result<Request<()>, Status>;

pub struct Host(Arc<Coordinator>);

#[tonic::async_trait]
impl HostService for Host {
    async fn get_status(
        &self,
        _: Request<GetStatusRequest>,
    ) -> Result<Response<GetStatusResponse>, Status> {
        let status = self.0.status();
        Ok(Response::new(GetStatusResponse {
            version: status.version.into(),
            commit: status.commit.into(),
            protocol_version: status.protocol_version,
            uptime_ms: Some(status.uptime.as_millis().try_into().unwrap_or(u64::MAX)),
        }))
    }
}

pub fn host_service(
    coordinator: Arc<Coordinator>,
) -> InterceptedService<HostServiceServer<Host>, Check> {
    HostServiceServer::with_interceptor(Host(coordinator), check_protocol_version)
}

fn check_protocol_version(request: Request<()>) -> Result<Request<()>, Status> {
    if has_supported_protocol_version(request.metadata().as_ref()) {
        Ok(request)
    } else {
        Err(Status::failed_precondition(format!(
            "the running Coordinator speaks protocol version {PROTOCOL_VERSION} and this call does \
             not: restart the Coordinator"
        )))
    }
}

#[cfg(test)]
mod tests {
    use brig_proto::host::host_service_client::HostServiceClient;
    use brig_proto::{PROTOCOL_VERSION_HEADER, send_protocol_version};
    use jiff::Timestamp;
    use prost::Message;
    use tokio::sync::watch;
    use tonic::Code;
    use tonic::client::Grpc;
    use tonic::codegen::http::uri::PathAndQuery;
    use tonic::transport::Channel;
    use tonic_prost::ProstCodec;

    use super::*;
    use crate::Clock;
    use crate::server::tests::Served;

    #[tokio::test]
    async fn get_status_answers_with_this_build() {
        let served = Served::new(Clock::system()).await;
        let channel = served.host_channel().await;
        let answer = HostServiceClient::with_interceptor(channel, send_protocol_version)
            .get_status(GetStatusRequest {})
            .await
            .unwrap()
            .into_inner();
        assert_eq!(answer.version, crate::VERSION);
        assert_eq!(answer.commit, crate::COMMIT);
        assert_eq!(answer.protocol_version, PROTOCOL_VERSION);
    }

    #[tokio::test]
    async fn the_uptime_follows_the_injected_clock_and_is_never_less_than_nothing() {
        let (time, clock) = watch::channel(Timestamp::constant(1_000, 0));
        let served = Served::new(Clock::set_by(clock)).await;
        let channel = served.host_channel().await;
        let mut client = HostServiceClient::with_interceptor(channel, send_protocol_version);
        for (second, uptime_ms) in [(1_000, 0), (2_200, 1_200_000), (900, 0)] {
            time.send(Timestamp::constant(second, 0)).unwrap();
            let answer = client.get_status(GetStatusRequest {}).await.unwrap();
            assert_eq!(answer.into_inner().uptime_ms, Some(uptime_ms));
        }
    }

    #[tokio::test]
    async fn another_protocol_version_is_told_to_restart_the_coordinator() {
        let served = Served::new(Clock::system()).await;
        let channel = served.host_channel().await;
        for version in [None, Some(PROTOCOL_VERSION + 1)] {
            let mut request = Request::new(GetStatusRequest {});
            if let Some(version) = version {
                let metadata = request.metadata_mut();
                metadata.insert(PROTOCOL_VERSION_HEADER, version.into());
            }
            let refusal = HostServiceClient::new(channel.clone())
                .get_status(request)
                .await
                .unwrap_err();
            assert_eq!(refusal.code(), Code::FailedPrecondition);
            assert!(refusal.message().ends_with("restart the Coordinator"));
        }
    }

    #[derive(Clone, PartialEq, Message)]
    struct UnknownField {
        #[prost(uint32, tag = "15")]
        value: u32,
    }

    async fn send_unknown_field(channel: Channel, version: u32) -> Status {
        let mut request = Request::new(UnknownField { value: 1 });
        request
            .metadata_mut()
            .insert(PROTOCOL_VERSION_HEADER, version.into());
        let mut client = Grpc::new(channel);
        client.ready().await.unwrap();
        client
            .unary(
                request,
                PathAndQuery::from_static("/brig.host.v1.HostService/GetStatus"),
                ProstCodec::<UnknownField, GetStatusResponse>::default(),
            )
            .await
            .unwrap_err()
    }

    #[tokio::test]
    async fn an_unknown_field_is_refused_after_the_version_is_checked() {
        let served = Served::new(Clock::system()).await;
        let channel = served.host_channel().await;
        let refusal = send_unknown_field(channel.clone(), PROTOCOL_VERSION).await;
        assert_eq!(refusal.code(), Code::InvalidArgument);
        let refusal = send_unknown_field(channel, PROTOCOL_VERSION + 1).await;
        assert_eq!(refusal.code(), Code::FailedPrecondition);
    }
}
