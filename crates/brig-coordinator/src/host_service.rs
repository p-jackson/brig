use std::error::Error;
use std::sync::Arc;

use brig_domain::{HistoryFilter, Malformed, ProjectName, ProjectRename};
use brig_proto::host::host_service_server::{HostService, HostServiceServer};
use brig_proto::host::{
    self, CreateProjectRequest, CreateProjectResponse, GetHistoryRequest, GetHistoryResponse,
    GetStatusRequest, GetStatusResponse, ListProjectsRequest, ListProjectsResponse,
    RenameProjectRequest, RenameProjectResponse, host_side_change,
};
use brig_proto::worker::{Refusal, RefusalReason};
use brig_proto::{PROTOCOL_VERSION, has_supported_protocol_version};
use tonic::body::Body;
use tonic::codegen::http;
use tonic::{Request, Response, Status};

use crate::gate::{Check, Gate, check_grpc};
use crate::{Change, ChangeError, Coordinator, Door, HostSideChange, Project, StoreError};

pub struct Host(Arc<Coordinator>);

#[tonic::async_trait]
#[deny(clippy::missing_trait_methods)]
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

    async fn create_project(
        &self,
        request: Request<CreateProjectRequest>,
    ) -> Result<Response<CreateProjectResponse>, Status> {
        let name: ProjectName = checked(request)?;
        self.0
            .create_project(&name, Door::Socket)
            .await
            .map_err(refused)?;
        Ok(Response::new(CreateProjectResponse {}))
    }

    async fn rename_project(
        &self,
        request: Request<RenameProjectRequest>,
    ) -> Result<Response<RenameProjectResponse>, Status> {
        let rename: ProjectRename = checked(request)?;
        self.0
            .rename_project(&rename, Door::Socket)
            .await
            .map_err(refused)?;
        Ok(Response::new(RenameProjectResponse {}))
    }

    async fn list_projects(
        &self,
        _: Request<ListProjectsRequest>,
    ) -> Result<Response<ListProjectsResponse>, Status> {
        let projects = self.0.projects().await.map_err(failed)?;
        Ok(Response::new(ListProjectsResponse {
            projects: projects.into_iter().map(Into::into).collect(),
        }))
    }

    async fn get_history(
        &self,
        request: Request<GetHistoryRequest>,
    ) -> Result<Response<GetHistoryResponse>, Status> {
        let filter: HistoryFilter = checked(request)?;
        let changes = self.0.history(&filter).await.map_err(failed)?;
        Ok(Response::new(GetHistoryResponse {
            changes: changes.into_iter().map(Into::into).collect(),
        }))
    }
}

fn checked<Q, T: TryFrom<Q, Error = Malformed>>(request: Request<Q>) -> Result<T, Status> {
    T::try_from(request.into_inner()).map_err(|malformed| {
        Refusal::of_field(malformed.field()).status_saying(malformed.to_string())
    })
}

fn refused(error: ChangeError) -> Status {
    match error {
        ChangeError::UnknownProject(_) => Status::not_found(error.to_string()),
        ChangeError::ProjectNameTaken(_) => Status::already_exists(error.to_string()),
        ChangeError::Store(error) => failed(error),
    }
}

fn failed(error: StoreError) -> Status {
    let answer = Refusal::from(RefusalReason::CoordinatorFailed)
        .status_saying(format!("{error}: the Coordinator's log says why"));
    let error: Box<dyn Error> = error.into();
    tracing::error!(error, "a call from the host side failed");
    answer
}

impl From<Project> for host::Project {
    fn from(project: Project) -> Self {
        Self { name: project.name }
    }
}

impl From<HostSideChange> for host::HostSideChange {
    fn from(entry: HostSideChange) -> Self {
        let door = match entry.door {
            Door::Board => host::Door::Board,
            Door::Socket => host::Door::Socket,
        };
        Self {
            at_ms: entry.at.as_millisecond(),
            door: door.into(),
            change: Some(entry.change.into()),
        }
    }
}

impl From<Change> for host_side_change::Change {
    fn from(change: Change) -> Self {
        match change {
            Change::ProjectCreated { name } => Self::ProjectCreated(host::ProjectCreated { name }),
            Change::ProjectRenamed { old_name, new_name } => {
                Self::ProjectRenamed(host::ProjectRenamed { old_name, new_name })
            }
        }
    }
}

pub fn host_service(coordinator: Arc<Coordinator>) -> Gate<HostServiceServer<Host>, impl Check> {
    Gate::new(HostServiceServer::new(Host(coordinator)), check)
}

fn check(request: &http::Request<Body>) -> Result<(), Status> {
    if !has_supported_protocol_version(request.headers()) {
        return Err(Refusal::from(RefusalReason::Version).status_saying(format!(
            "the running Coordinator speaks protocol version {PROTOCOL_VERSION} and this call \
             does not: restart the Coordinator"
        )));
    }
    check_grpc(request)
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

    #[tokio::test]
    async fn a_change_is_recorded_with_its_time_and_the_socket_and_a_refusal_is_not() {
        let (time, clock) = watch::channel(Timestamp::constant(1, 0));
        let served = Served::new(Clock::set_by(clock)).await;
        let channel = served.host_channel().await;
        let mut client = HostServiceClient::with_interceptor(channel, send_protocol_version);
        let create = |name: &str| CreateProjectRequest { name: name.into() };
        let rename = |old_name: &str, new_name: &str| RenameProjectRequest {
            old_name: old_name.into(),
            new_name: new_name.into(),
        };
        client.create_project(create("web")).await.unwrap();
        time.send(Timestamp::constant(2, 0)).unwrap();
        client.create_project(create("api")).await.unwrap();
        time.send(Timestamp::constant(3, 0)).unwrap();
        client.rename_project(rename("web", "site")).await.unwrap();

        for (name, code) in [
            ("api", Code::AlreadyExists),
            ("", Code::InvalidArgument),
            ("Web", Code::InvalidArgument),
        ] {
            let refusal = client.create_project(create(name)).await.unwrap_err();
            assert_eq!(refusal.code(), code, "{name}");
        }
        for (old_name, new_name, code) in [
            ("web", "shop", Code::NotFound),
            ("web", "api", Code::NotFound),
            ("site", "api", Code::AlreadyExists),
            ("site", "site", Code::AlreadyExists),
            ("site", "Shop", Code::InvalidArgument),
        ] {
            let request = rename(old_name, new_name);
            let refusal = client.rename_project(request).await.unwrap_err();
            assert_eq!(refusal.code(), code, "{old_name} to {new_name}");
        }

        let listed = client.list_projects(ListProjectsRequest {}).await.unwrap();
        let project = |name: &str| host::Project { name: name.into() };
        assert_eq!(
            listed.into_inner().projects,
            [project("api"), project("site")]
        );
        let changes = [
            (1_000, Change::ProjectCreated { name: "web".into() }),
            (2_000, Change::ProjectCreated { name: "api".into() }),
            (
                3_000,
                Change::ProjectRenamed {
                    old_name: "web".into(),
                    new_name: "site".into(),
                },
            ),
        ]
        .map(|(at_ms, change)| host::HostSideChange {
            at_ms,
            door: host::Door::Socket.into(),
            change: Some(change.into()),
        });
        for (since_ms, left_out) in [(None, 0), (Some(2_000), 1), (Some(3_001), 3)] {
            let request = GetHistoryRequest { since_ms };
            let history = client.get_history(request).await.unwrap().into_inner();
            assert_eq!(history.changes, changes[left_out..], "{since_ms:?}");
        }
        let since_ms = Some(i64::MAX);
        let refusal = client.get_history(GetHistoryRequest { since_ms }).await;
        let refusal = refusal.unwrap_err();
        assert_eq!(refusal.code(), Code::InvalidArgument);
        let detail = Refusal::from_status(&refusal);
        assert_eq!(detail, Some(Refusal::of_field("since_ms")));
    }

    #[tokio::test]
    async fn a_database_that_fails_is_the_coordinators_fault() {
        let served = Served::new(Clock::system()).await;
        let channel = served.host_channel().await;
        let mut client = HostServiceClient::with_interceptor(channel, send_protocol_version);
        served.coordinator.store.close().await;
        let name = "web".to_owned();
        let created = client.create_project(CreateProjectRequest { name }).await;
        assert_eq!(created.unwrap_err().code(), Code::Internal);
        let listed = client.list_projects(ListProjectsRequest {}).await;
        assert_eq!(listed.unwrap_err().code(), Code::Internal);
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
        let detail = Refusal::from_status(&refusal);
        assert_eq!(detail, Some(RefusalReason::NotCanonical.into()));
        let refusal = send_unknown_field(channel, PROTOCOL_VERSION + 1).await;
        assert_eq!(refusal.code(), Code::FailedPrecondition);
    }
}
