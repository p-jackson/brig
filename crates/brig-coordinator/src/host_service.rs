use std::error::Error;
use std::sync::Arc;
use std::time::Duration;
use std::{io, mem};

use brig_domain::{
    AttachmentId, DefaultWatchedPath, FollowUpFilter, GitHubRepository, HistoryFilter, Malformed,
    MatchedPath, NewGuidance, NewRejection, NewRepository, NewSendBack, NewTasks, NewWorker,
    PaneHold, ProjectName, ProjectRename, RepositoryEdit, RepositoryName, RiskLevel, TaskAndReason,
    TaskEdit, TaskFilter, TaskId, UncheckedBaseWait, UsageFilter, WorkerName, WorkerRemoval,
    most_to_name,
};
use brig_proto::host::host_service_server::{HostService, HostServiceServer};
use brig_proto::host::{
    self, AddGuidanceRequest, AddGuidanceResponse, AddRepositoryRequest, AddRepositoryResponse,
    AddTasksRequest, AddTasksResponse, CancelTaskRequest, CancelTaskResponse,
    CheckRepositoryRequest, CheckRepositoryResponse, ConfirmWorkerRequest, ConfirmWorkerResponse,
    CreateProjectRequest, CreateProjectResponse, DeleteLeftoverRequest, DeleteLeftoverResponse,
    EditRepositoryRequest, EditRepositoryResponse, EditTaskRequest, EditTaskResponse,
    EndBoardSessionsRequest, EndBoardSessionsResponse, FreeWorkerNameRequest,
    FreeWorkerNameResponse, GetAttachmentRequest, GetAttachmentResponse, GetHistoryRequest,
    GetHistoryResponse, GetStatusRequest, GetStatusResponse, GetTaskRequest, GetTaskResponse,
    GetTaskUsageRequest, GetTaskUsageResponse, HoldPaneRequest, HoldPaneResponse,
    ListFollowUpsRequest, ListFollowUpsResponse, ListLeftoversRequest, ListLeftoversResponse,
    ListProjectsRequest, ListProjectsResponse, ListRefusalsRequest, ListRefusalsResponse,
    ListRepositoriesRequest, ListRepositoriesResponse, ListTasksRequest, ListTasksResponse,
    ListUsageRequest, ListUsageResponse, ListWorkersRequest, ListWorkersResponse,
    MarkFollowUpRequest, MarkFollowUpResponse, OpenBoardRequest, OpenBoardResponse,
    OpenReviewRequest, OpenReviewResponse, RegisterWorkerRequest, RegisterWorkerResponse,
    RejectRequest, RejectResponse, ReleaseTaskRequest, ReleaseTaskResponse,
    RemoveRepositoryRequest, RemoveRepositoryResponse, RemoveWorkerRequest, RemoveWorkerResponse,
    RenameProjectRequest, RenameProjectResponse, SendBackRequest, SendBackResponse,
    TestAlertRequest, TestAlertResponse, WaitForUncheckedBaseRequest, WaitForUncheckedBaseResponse,
    WorkerConfirmed, WorkerRegistered, host_side_change,
};
use brig_proto::worker::{Refusal, RefusalReason};
use brig_proto::{PROTOCOL_VERSION, has_supported_protocol_version};
use jiff::Timestamp;
use tokio::sync::watch;
use tokio::time::timeout;
use tonic::body::Body;
use tonic::codegen::http;
use tonic::{Code, Request, Response, Status};

use crate::connection::Caller;
use crate::gate::{Check, Gate, check_grpc};
use crate::server::hold;
use crate::{
    AddedTasks, AlertCommandStanding, Attachment, Change, ChangeError, CheckRepositoryError, Claim,
    Coordinator, DeleteLeftoverError, DependenciesNotInLine, Door, DroppedTaskChange, DroppedUsage,
    Edited, EditedRepository, EditedTask, FollowUp, HoldPaneError, HostSideChange, Leftover,
    OpenBoardError, OpenReviewError, OpenedPullRequest, Overview, PaneStanding, Project, ReadError,
    RecordedUsage, RefusalRow, RegisterWorkerError, RemovedWorker, Report, Repository, StoreError,
    StuckReason, Task, TaskChange, TaskSummary, TaskUsage, Unknown, UsageUnderClaim, Verdict,
    WaitingTask, Worker, WorkerStanding,
};

const MOST_NAMED: usize = 20;
const LONGEST_WAIT_OF_STATUS: Duration = Duration::from_secs(3);

pub struct Host {
    coordinator: Arc<Coordinator>,
    stopped: watch::Receiver<()>,
}

#[tonic::async_trait]
#[deny(clippy::missing_trait_methods)]
impl HostService for Host {
    async fn get_status(
        &self,
        _: Request<GetStatusRequest>,
    ) -> Result<Response<GetStatusResponse>, Status> {
        let written = soon(self.coordinator.write_refusals(), StoreError::Write).await;
        let read = soon(self.coordinator.overview(), StoreError::Read).await;
        let (overview, failure) = match read {
            Ok(overview) => (Some(overview), written.err()),
            Err(error) => (None, Some(error)),
        };
        let status = self.coordinator.status();
        Ok(Response::new(GetStatusResponse {
            needs_you: overview.as_ref().map(Into::into),
            counts: overview.as_ref().map(Into::into),
            needs_you_failure: failure.map(|error| {
                let failure = format!("{error}: the Coordinator's log says why");
                let error: &dyn Error = &error;
                tracing::warn!(error, "could not say all that needs the Operator");
                failure
            }),
            version: status.version.into(),
            commit: status.commit.into(),
            protocol_version: status.protocol_version,
            uptime_ms: Some(status.uptime.as_millis().try_into().unwrap_or(u64::MAX)),
            alert_command: host::AlertCommandStanding::from(&status.alert_command).into(),
            alert_failure: match status.alert_command {
                AlertCommandStanding::Failed(reason) => Some(reason),
                _ => None,
            },
        }))
    }

    async fn create_project(
        &self,
        request: Request<CreateProjectRequest>,
    ) -> Result<Response<CreateProjectResponse>, Status> {
        let name: ProjectName = checked(request)?;
        self.coordinator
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
        self.coordinator
            .rename_project(&rename, Door::Socket)
            .await
            .map_err(refused)?;
        Ok(Response::new(RenameProjectResponse {}))
    }

    async fn list_projects(
        &self,
        _: Request<ListProjectsRequest>,
    ) -> Result<Response<ListProjectsResponse>, Status> {
        let projects = self.coordinator.projects().await.map_err(failed)?;
        Ok(Response::new(ListProjectsResponse {
            projects: projects.into_iter().map(Into::into).collect(),
        }))
    }

    async fn register_worker(
        &self,
        request: Request<RegisterWorkerRequest>,
    ) -> Result<Response<RegisterWorkerResponse>, Status> {
        let worker: NewWorker = checked(request)?;
        let registered = self.coordinator.register_worker(worker, Door::Socket).await;
        let registration = registered.map_err(not_registered)?;
        Ok(Response::new(RegisterWorkerResponse {
            name: registration.name.to_string(),
            token: registration.token.as_str().into(),
            port: registration.port.into(),
            id: registration.worker,
        }))
    }

    async fn confirm_worker(
        &self,
        request: Request<ConfirmWorkerRequest>,
    ) -> Result<Response<ConfirmWorkerResponse>, Status> {
        let name: WorkerName = checked(request)?;
        self.coordinator
            .confirm_worker(&name, Door::Socket)
            .await
            .map_err(refused)?;
        Ok(Response::new(ConfirmWorkerResponse {}))
    }

    async fn remove_worker(
        &self,
        request: Request<RemoveWorkerRequest>,
    ) -> Result<Response<RemoveWorkerResponse>, Status> {
        let removal: WorkerRemoval = checked(request)?;
        let removed = self.coordinator.remove_worker(removal, Door::Socket).await;
        let RemovedWorker { id, checkout } = removed.map_err(refused)?;
        Ok(Response::new(RemoveWorkerResponse { checkout, id }))
    }

    async fn free_worker_name(
        &self,
        request: Request<FreeWorkerNameRequest>,
    ) -> Result<Response<FreeWorkerNameResponse>, Status> {
        let id = request.into_inner().id;
        self.coordinator
            .free_worker_name(id)
            .await
            .map_err(refused)?;
        Ok(Response::new(FreeWorkerNameResponse {}))
    }

    async fn list_workers(
        &self,
        _: Request<ListWorkersRequest>,
    ) -> Result<Response<ListWorkersResponse>, Status> {
        let workers = self.coordinator.workers().await.map_err(failed)?;
        Ok(Response::new(ListWorkersResponse {
            workers: workers.into_iter().map(Into::into).collect(),
        }))
    }

    async fn hold_pane(
        &self,
        request: Request<HoldPaneRequest>,
    ) -> Result<Response<HoldPaneResponse>, Status> {
        let caller = request.extensions().get::<Caller>().cloned();
        let caller = caller.ok_or_else(|| RefusalReason::CoordinatorFailed.status())?;
        let wanted: PaneHold = checked(request)?;
        let answer = self.coordinator.hold_pane(&wanted, &caller);
        let answer = hold(self.stopped.clone(), answer).await?;
        let (standing, task) = answer.map_err(not_held)?;
        Ok(Response::new(HoldPaneResponse {
            standing: host::WorkStanding::from(standing).into(),
            task_id: task.map(|task| task.0),
        }))
    }

    async fn wait_for_unchecked_base(
        &self,
        request: Request<WaitForUncheckedBaseRequest>,
    ) -> Result<Response<WaitForUncheckedBaseResponse>, Status> {
        let wait: UncheckedBaseWait = checked(request)?;
        let answer = self.coordinator.wait_for_unchecked_base(&wait);
        let answer = hold(self.stopped.clone(), answer).await?;
        let unchecked = answer.map_err(not_held)?;
        Ok(Response::new(WaitForUncheckedBaseResponse {
            task_id: unchecked.task.0,
            base: unchecked.base.to_string(),
            checkout: unchecked.checkout.to_string_lossy().into_owned(),
        }))
    }

    async fn add_repository(
        &self,
        request: Request<AddRepositoryRequest>,
    ) -> Result<Response<AddRepositoryResponse>, Status> {
        let repository: NewRepository = checked(request)?;
        self.coordinator
            .add_repository(&repository, Door::Socket)
            .await
            .map_err(refused)?;
        Ok(Response::new(AddRepositoryResponse {}))
    }

    async fn edit_repository(
        &self,
        request: Request<EditRepositoryRequest>,
    ) -> Result<Response<EditRepositoryResponse>, Status> {
        let edit: RepositoryEdit = checked(request)?;
        let edited = self.coordinator.edit_repository(&edit, Door::Socket).await;
        edited.map_err(refused)?;
        Ok(Response::new(EditRepositoryResponse {}))
    }

    async fn remove_repository(
        &self,
        request: Request<RemoveRepositoryRequest>,
    ) -> Result<Response<RemoveRepositoryResponse>, Status> {
        let name: RepositoryName = checked(request)?;
        self.coordinator
            .remove_repository(&name, Door::Socket)
            .await
            .map_err(refused)?;
        Ok(Response::new(RemoveRepositoryResponse {}))
    }

    async fn list_repositories(
        &self,
        _: Request<ListRepositoriesRequest>,
    ) -> Result<Response<ListRepositoriesResponse>, Status> {
        let repositories = self.coordinator.repositories().await.map_err(failed)?;
        Ok(Response::new(ListRepositoriesResponse {
            repositories: repositories.into_iter().map(Into::into).collect(),
        }))
    }

    async fn check_repository(
        &self,
        request: Request<CheckRepositoryRequest>,
    ) -> Result<Response<CheckRepositoryResponse>, Status> {
        let name: RepositoryName = checked(request)?;
        self.coordinator
            .check_repository(&name)
            .await
            .map_err(|error| match error {
                CheckRepositoryError::Unknown(unknown) => not_found(&unknown),
                CheckRepositoryError::Checkout(_)
                | CheckRepositoryError::SetupScript(_)
                | CheckRepositoryError::Moved { .. }
                | CheckRepositoryError::OriginMoved { .. } => {
                    Status::failed_precondition(error.to_string())
                }
                CheckRepositoryError::Store(error) => failed(error),
            })?;
        Ok(Response::new(CheckRepositoryResponse {}))
    }

    async fn add_tasks(
        &self,
        request: Request<AddTasksRequest>,
    ) -> Result<Response<AddTasksResponse>, Status> {
        let tasks: NewTasks = checked(request)?;
        let added = self.coordinator.add_tasks(&tasks, Door::Socket).await;
        let AddedTasks { ids, not_in_line } = added.map_err(refused)?;
        Ok(Response::new(AddTasksResponse {
            ids: ids.into_iter().map(|id| id.0).collect(),
            not_in_line: not_in_line.into_iter().map(Into::into).collect(),
        }))
    }

    async fn edit_task(
        &self,
        request: Request<EditTaskRequest>,
    ) -> Result<Response<EditTaskResponse>, Status> {
        let edit: TaskEdit = checked(request)?;
        let edited = self.coordinator.edit_task(&edit, Door::Socket).await;
        edited.map_err(refused)?;
        Ok(Response::new(EditTaskResponse {}))
    }

    async fn cancel_task(
        &self,
        request: Request<CancelTaskRequest>,
    ) -> Result<Response<CancelTaskResponse>, Status> {
        let cancel: TaskAndReason = checked(request)?;
        let cancelled = self.coordinator.cancel_task(&cancel, Door::Socket).await;
        cancelled.map_err(refused)?;
        Ok(Response::new(CancelTaskResponse {}))
    }

    async fn release_task(
        &self,
        request: Request<ReleaseTaskRequest>,
    ) -> Result<Response<ReleaseTaskResponse>, Status> {
        let release: TaskAndReason = checked(request)?;
        let released = self.coordinator.release_task(&release, Door::Socket).await;
        released.map_err(refused)?;
        Ok(Response::new(ReleaseTaskResponse {}))
    }

    async fn add_guidance(
        &self,
        request: Request<AddGuidanceRequest>,
    ) -> Result<Response<AddGuidanceResponse>, Status> {
        let most_bytes = self.coordinator.config.attachment_bytes;
        let guidance = NewGuidance::checked(request.into_inner(), most_bytes);
        let guidance = guidance.map_err(|malformed| not_accepted(&malformed))?;
        let added = self.coordinator.add_guidance(&guidance, Door::Socket).await;
        let id = added.map_err(refused)?;
        Ok(Response::new(AddGuidanceResponse {
            attachment_id: id.0,
        }))
    }

    async fn send_back(
        &self,
        request: Request<SendBackRequest>,
    ) -> Result<Response<SendBackResponse>, Status> {
        let most_bytes = self.coordinator.config.attachment_bytes;
        let sent = NewSendBack::checked(request.into_inner(), most_bytes);
        let sent = sent.map_err(|malformed| not_accepted(&malformed))?;
        let decided = self.coordinator.send_back(&sent, Door::Socket).await;
        let (decided, feedback) = decided.map_err(refused)?;
        Ok(Response::new(SendBackResponse {
            attachment_id: feedback.0,
            is_listening: decided.is_listening,
            worker: decided.worker,
        }))
    }

    async fn reject(
        &self,
        request: Request<RejectRequest>,
    ) -> Result<Response<RejectResponse>, Status> {
        let rejection: NewRejection = checked(request)?;
        let decided = self.coordinator.reject(&rejection, Door::Socket).await;
        let decided = decided.map_err(refused)?;
        Ok(Response::new(RejectResponse {
            is_listening: decided.is_listening,
            worker: decided.worker,
        }))
    }

    async fn open_review(
        &self,
        request: Request<OpenReviewRequest>,
    ) -> Result<Response<OpenReviewResponse>, Status> {
        let task = TaskId(request.into_inner().task_id);
        let review = self.coordinator.open_review(task).await;
        let review = review.map_err(not_laid_out)?;
        let changes = review.changes.into_iter();
        Ok(Response::new(OpenReviewResponse {
            path: review.path.display().to_string(),
            commit: review.commit.to_string(),
            edit: review.edit.map(|edit| edit.to_string()),
            checkout: review.checkout.display().to_string(),
            settings_that_may_run_its_files: review.settings_that_may_run_its_files,
            changes: changes
                .map(|change| host::ReviewedChange {
                    key: change.key.to_string(),
                    base: change.base.to_string(),
                    head: change.head.to_string(),
                })
                .collect(),
        }))
    }

    async fn list_leftovers(
        &self,
        _: Request<ListLeftoversRequest>,
    ) -> Result<Response<ListLeftoversResponse>, Status> {
        let leftovers = self.coordinator.leftovers().await.map_err(failed)?;
        Ok(Response::new(ListLeftoversResponse {
            leftovers: leftovers.into_iter().map(Into::into).collect(),
        }))
    }

    async fn delete_leftover(
        &self,
        request: Request<DeleteLeftoverRequest>,
    ) -> Result<Response<DeleteLeftoverResponse>, Status> {
        let id = request.into_inner().id;
        let deleted = self.coordinator.delete_leftover(id, Door::Socket).await;
        let deleted = deleted.map_err(not_deleted)?;
        Ok(Response::new(DeleteLeftoverResponse {
            remaining_ref: deleted.remaining_ref.map(|left| host::RemainingRef {
                name: left.name,
                checkout: left.checkout.display().to_string(),
            }),
            worktree: deleted.worktree.map(Into::into),
        }))
    }

    async fn list_tasks(
        &self,
        request: Request<ListTasksRequest>,
    ) -> Result<Response<ListTasksResponse>, Status> {
        let filter: TaskFilter = checked(request)?;
        let tasks = self.coordinator.tasks(&filter).await.map_err(unread)?;
        Ok(Response::new(ListTasksResponse {
            tasks: tasks.into_iter().map(Into::into).collect(),
        }))
    }

    async fn get_task(
        &self,
        request: Request<GetTaskRequest>,
    ) -> Result<Response<GetTaskResponse>, Status> {
        let id = TaskId(request.into_inner().id);
        let task = self.coordinator.task(id).await.map_err(unread)?;
        Ok(Response::new(task.into()))
    }

    async fn get_attachment(
        &self,
        request: Request<GetAttachmentRequest>,
    ) -> Result<Response<GetAttachmentResponse>, Status> {
        let id = AttachmentId(request.into_inner().id);
        let (attachment, text) = self.coordinator.attachment(id).await.map_err(unread)?;
        Ok(Response::new(GetAttachmentResponse {
            attachment: Some(attachment.into()),
            text,
        }))
    }

    async fn list_follow_ups(
        &self,
        request: Request<ListFollowUpsRequest>,
    ) -> Result<Response<ListFollowUpsResponse>, Status> {
        let filter: FollowUpFilter = checked(request)?;
        let follow_ups = self.coordinator.follow_ups(&filter).await.map_err(unread)?;
        Ok(Response::new(ListFollowUpsResponse {
            follow_ups: follow_ups.into_iter().map(Into::into).collect(),
        }))
    }

    async fn mark_follow_up(
        &self,
        request: Request<MarkFollowUpRequest>,
    ) -> Result<Response<MarkFollowUpResponse>, Status> {
        let MarkFollowUpRequest { id, is_dealt_with } = request.into_inner();
        self.coordinator
            .mark_follow_up(AttachmentId(id), is_dealt_with, Door::Socket)
            .await
            .map_err(refused)?;
        Ok(Response::new(MarkFollowUpResponse {}))
    }

    async fn get_history(
        &self,
        request: Request<GetHistoryRequest>,
    ) -> Result<Response<GetHistoryResponse>, Status> {
        let filter: HistoryFilter = checked(request)?;
        let changes = self.coordinator.history(&filter).await.map_err(unread)?;
        Ok(Response::new(GetHistoryResponse {
            changes: changes.into_iter().map(Into::into).collect(),
        }))
    }

    async fn list_refusals(
        &self,
        _: Request<ListRefusalsRequest>,
    ) -> Result<Response<ListRefusalsResponse>, Status> {
        let rows = self.coordinator.refusals().await.map_err(failed)?;
        Ok(Response::new(ListRefusalsResponse {
            rows: rows.into_iter().map(Into::into).collect(),
        }))
    }

    async fn get_task_usage(
        &self,
        request: Request<GetTaskUsageRequest>,
    ) -> Result<Response<GetTaskUsageResponse>, Status> {
        let task = TaskId(request.into_inner().id);
        let usage = self.coordinator.task_usage(task).await.map_err(unread)?;
        Ok(Response::new(usage.into()))
    }

    async fn list_usage(
        &self,
        request: Request<ListUsageRequest>,
    ) -> Result<Response<ListUsageResponse>, Status> {
        let filter: UsageFilter = checked(request)?;
        let rows = self.coordinator.usage(&filter).await.map_err(unread)?;
        let dropped = self.coordinator.dropped_usage(&filter).await;
        let dropped = dropped.map_err(failed)?;
        Ok(Response::new(ListUsageResponse {
            rows: rows.into_iter().map(Into::into).collect(),
            dropped: dropped.into_iter().map(Into::into).collect(),
        }))
    }

    async fn test_alert(
        &self,
        _: Request<TestAlertRequest>,
    ) -> Result<Response<TestAlertResponse>, Status> {
        let sent = self.coordinator.test_alert().await;
        sent.map_err(|error| Status::failed_precondition(error.to_string()))?;
        Ok(Response::new(TestAlertResponse {}))
    }

    async fn open_board(
        &self,
        _: Request<OpenBoardRequest>,
    ) -> Result<Response<OpenBoardResponse>, Status> {
        self.coordinator.open_board().await.map_err(not_opened)?;
        Ok(Response::new(OpenBoardResponse {}))
    }

    async fn end_board_sessions(
        &self,
        _: Request<EndBoardSessionsRequest>,
    ) -> Result<Response<EndBoardSessionsResponse>, Status> {
        self.coordinator
            .end_board_sessions()
            .await
            .map_err(failed)?;
        Ok(Response::new(EndBoardSessionsResponse {}))
    }
}

fn checked<Q, T: TryFrom<Q, Error = Malformed>>(request: Request<Q>) -> Result<T, Status> {
    T::try_from(request.into_inner()).map_err(|malformed| not_accepted(&malformed))
}

fn not_accepted(malformed: &Malformed) -> Status {
    Refusal::from(malformed).status_saying(malformed.to_string())
}

fn refused(error: ChangeError) -> Status {
    match error {
        ChangeError::Store(error) => failed(error),
        ChangeError::Malformed(malformed) => not_accepted(&malformed),
        error => Status::new(code_of(&error), error.to_string()),
    }
}

fn code_of(error: &ChangeError) -> Code {
    match error {
        ChangeError::Unknown(_) | ChangeError::NoWatchedPath { .. } => Code::NotFound,
        ChangeError::ProjectNameTaken(_)
        | ChangeError::RepositoryNameTaken(_)
        | ChangeError::WatchedPathTaken { .. }
        | ChangeError::WorkerNameTaken(_) => Code::AlreadyExists,
        ChangeError::DependencyInAnotherProject { .. }
        | ChangeError::DependencyCycle { .. }
        | ChangeError::NotADependency { .. }
        | ChangeError::Malformed(_)
        | ChangeError::NotAFollowUp { .. }
        | ChangeError::NoWorkerNameLeft(_)
        | ChangeError::SetupScript(_) => Code::InvalidArgument,
        ChangeError::Checkout(_)
        | ChangeError::CheckoutHoldsSetupScript { .. }
        | ChangeError::RepositoryNotOnGitHub(_)
        | ChangeError::RepositoryNeededOnGitHub { .. }
        | ChangeError::RepositoryTasksClaimed { .. }
        | ChangeError::RepositoryInUse { .. }
        | ChangeError::TaskClaimed(_)
        | ChangeError::FollowUpDealtWith(_)
        | ChangeError::TaskEnded { .. }
        | ChangeError::TaskNotClaimed { .. }
        | ChangeError::NotTheCurrentClaim { .. }
        | ChangeError::NoLongerHeldUp { .. }
        | ChangeError::TaskNotWaitingForReview { .. }
        | ChangeError::NotTheCurrentVerdict { .. }
        | ChangeError::NotBuilt { .. }
        | ChangeError::WorkerHoldsTask { .. } => Code::FailedPrecondition,
        ChangeError::TooManyWatchedPaths(_) => Code::ResourceExhausted,
        ChangeError::InTask { reason, .. } => code_of(reason),
        ChangeError::Store(_) => Code::Internal,
    }
}

fn not_held(error: HoldPaneError) -> Status {
    match error {
        HoldPaneError::Unknown(unknown) => not_found(&unknown),
        HoldPaneError::Unfinished(_) => Status::failed_precondition(error.to_string()),
        HoldPaneError::AlreadyOpen(ref worker) => {
            let worker = worker.to_string();
            host::PaneTaken { worker }.status_saying(error.to_string())
        }
        HoldPaneError::Store(error) => failed(error),
    }
}

fn not_registered(error: RegisterWorkerError) -> Status {
    match error {
        RegisterWorkerError::Change(error) => refused(error),
        RegisterWorkerError::NoFreePort(_) => Status::resource_exhausted(error.to_string()),
        RegisterWorkerError::Listen(_) | RegisterWorkerError::Token(_) => failed(error),
    }
}

fn unread(error: ReadError) -> Status {
    match error {
        ReadError::Unknown(unknown) => not_found(&unknown),
        ReadError::Store(error) => failed(error),
    }
}

fn not_found(unknown: &Unknown) -> Status {
    Status::not_found(unknown.to_string())
}

impl From<&AlertCommandStanding> for host::AlertCommandStanding {
    fn from(standing: &AlertCommandStanding) -> Self {
        match standing {
            AlertCommandStanding::Off => Self::Off,
            AlertCommandStanding::NotRun => Self::NotRun,
            AlertCommandStanding::Worked => Self::Worked,
            AlertCommandStanding::Failed(_) => Self::Failed,
        }
    }
}

fn not_opened(error: OpenBoardError) -> Status {
    match error {
        OpenBoardError::Link(_) => failed(error),
        OpenBoardError::Browser(_) => Status::failed_precondition(format!(
            "{error}: `browser_command` in the configuration file is what opens it"
        )),
    }
}

fn not_laid_out(error: OpenReviewError) -> Status {
    match error {
        OpenReviewError::Unknown(unknown) => not_found(&unknown),
        OpenReviewError::Failed { .. } => failed_on_disk(&error),
        OpenReviewError::Store(error) => failed(error),
        error => Status::failed_precondition(error.to_string()),
    }
}

fn not_deleted(error: DeleteLeftoverError) -> Status {
    match error {
        DeleteLeftoverError::Unknown(unknown) => not_found(&unknown),
        DeleteLeftoverError::Failed { .. } | DeleteLeftoverError::CommitNotDeleted { .. } => {
            failed_on_disk(&error)
        }
        DeleteLeftoverError::Store(error) => failed(error),
        error => Status::failed_precondition(error.to_string()),
    }
}

fn failed_on_disk(error: &(dyn Error + 'static)) -> Status {
    tracing::warn!(error, "a call from the host side failed");
    Status::failed_precondition(format!("{error}: the Coordinator's log says why"))
}

fn failed(error: impl Error + Send + Sync + 'static) -> Status {
    let answer = Refusal::from(RefusalReason::CoordinatorFailed)
        .status_saying(format!("{error}: the Coordinator's log says why"));
    let error: Box<dyn Error> = error.into();
    tracing::error!(error, "a call from the host side failed");
    answer
}

#[expect(
    clippy::disallowed_methods,
    reason = "a Clock that is set stands still, and a turn may never come"
)]
async fn soon<T>(
    work: impl Future<Output = Result<T, StoreError>>,
    failed: impl FnOnce(sqlx::Error) -> StoreError,
) -> Result<T, StoreError> {
    timeout(LONGEST_WAIT_OF_STATUS, work)
        .await
        .unwrap_or_else(|elapsed| Err(failed(io::Error::from(elapsed).into())))
}

fn first<T, S>(all: impl Iterator<Item = T>, send: impl Fn(T) -> S) -> (Vec<S>, u32) {
    let mut named: Vec<_> = all.collect();
    let count = in_32_bits(named.len());
    named.truncate(MOST_NAMED);
    (named.into_iter().map(send).collect(), count)
}

fn in_32_bits(count: usize) -> u32 {
    count.try_into().unwrap_or(u32::MAX)
}

impl From<&Overview> for host::NeedsYou {
    fn from(overview: &Overview) -> Self {
        let (tasks, all_tasks) = first(overview.waiting.iter(), host::WaitingTask::from);
        let (silent_workers, all_silent_workers) =
            first(overview.silent_workers(), |worker| host::SilentWorker {
                name: worker.name.clone(),
                task_id: worker.task.map_or(0, |task| task.0),
                last_check_in_at_ms: worker.last_check_in_at.map(Timestamp::as_millisecond),
            });
        let (unavailable_workers, all_unavailable_workers) =
            first(overview.unavailable_workers(), |worker| {
                host::UnavailableWorker {
                    name: worker.name.clone(),
                    standing: host::WorkerStanding::from(worker.standing).into(),
                    port: worker.port.into(),
                }
            });
        Self {
            tasks,
            all_tasks,
            silent_workers,
            all_silent_workers,
            unavailable_workers,
            all_unavailable_workers,
            unseen_refusals: in_32_bits(overview.unseen_refusals),
        }
    }
}

impl From<&WaitingTask> for host::WaitingTask {
    fn from(task: &WaitingTask) -> Self {
        Self {
            id: task.id.0,
            title: task.title.clone(),
            project: task.project.clone(),
            state: host::TaskState::from(task.state).into(),
            holder: task.worker.clone(),
            is_stuck: task.is_stuck,
            is_holder_silent: task.is_worker_silent,
        }
    }
}

impl From<&Overview> for host::Counts {
    fn from(overview: &Overview) -> Self {
        let (free_workers, all_free_workers) =
            first(overview.free_workers(), |worker| worker.name.clone());
        Self {
            waiting_for_you: in_32_bits(overview.waiting.len()),
            free_workers,
            all_free_workers,
            unseen_refusals: in_32_bits(overview.unseen_refusals),
        }
    }
}

impl From<WorkerStanding> for host::WorkerStanding {
    fn from(standing: WorkerStanding) -> Self {
        match standing {
            WorkerStanding::Pending => Self::Pending,
            WorkerStanding::PortTaken(_) => Self::PortTaken,
            WorkerStanding::Live => Self::Live,
            WorkerStanding::Removed => Self::Removed,
        }
    }
}

impl From<Project> for host::Project {
    fn from(project: Project) -> Self {
        Self { name: project.name }
    }
}

impl From<Worker> for host::Worker {
    fn from(worker: Worker) -> Self {
        let pane = match worker.pane {
            PaneStanding::NotKnownYet => host::PaneStanding::NotKnownYet,
            PaneStanding::NoPane => host::PaneStanding::NoPane,
            PaneStanding::PaneOpen => host::PaneStanding::PaneOpen,
            PaneStanding::Looping => host::PaneStanding::Looping,
        };
        Self {
            name: worker.name,
            repository: worker.repository_name,
            task_id: worker.task.map(|task| task.0),
            brig_worker_version: worker.brig_worker_version,
            kit_hash: worker.kit_hash,
            kits: worker.kits.map(|kits| host::Kits { kits }),
            last_check_in_at_ms: worker.last_check_in_at.map(Timestamp::as_millisecond),
            is_silent: worker.is_silent,
            idle_ms: worker
                .idle_for
                .map(|idle| idle.as_millis().try_into().unwrap_or(u64::MAX)),
            is_listening: worker.is_listening,
            standing: host::WorkerStanding::from(worker.standing).into(),
            port: worker.port.into(),
            pane: pane.into(),
        }
    }
}

impl From<Leftover> for host::Leftover {
    fn from(leftover: Leftover) -> Self {
        Self {
            id: leftover.id,
            task_id: leftover.task.0,
            path: leftover.path.display().to_string(),
            kept_at_ms: leftover.kept_at.as_millisecond(),
            commit: leftover.commit.map(|commit| commit.to_string()),
        }
    }
}

impl From<Repository> for host::Repository {
    fn from(repository: Repository) -> Self {
        let paths = repository.watched_paths;
        let default_watched_paths = DefaultWatchedPath::all()
            .map(|default| host::DefaultWatchedPath {
                pattern: default.pattern.into(),
                label: default.label.into(),
                is_on: paths.is_on(default),
            })
            .collect();
        let watched_paths = paths.own.into_iter().map(|path| host::WatchedPath {
            pattern: path.pattern,
            label: path.label,
        });
        Self {
            name: repository.name,
            path: repository.path,
            kits: repository.kits,
            setup_script: repository.setup_script,
            github_token_command: repository.github_token_command,
            github: repository
                .github
                .map(|GitHubRepository { owner, name }| host::GitHubRepository { owner, name }),
            watched_paths: watched_paths.collect(),
            default_watched_paths,
        }
    }
}

impl From<DependenciesNotInLine> for host::DependenciesNotInLine {
    fn from(found: DependenciesNotInLine) -> Self {
        Self {
            task_id: found.task.0,
            repository: found.repository,
            dependency_ids: found.dependencies.into_iter().map(|id| id.0).collect(),
        }
    }
}

impl From<TaskSummary> for host::TaskSummary {
    fn from(task: TaskSummary) -> Self {
        Self {
            id: task.id.0,
            project: task.project,
            kind: host::TaskKind::from(task.kind).into(),
            repository: task.repository,
            title: task.title,
            ticket: task.ticket,
            is_part_of_ticket: task.is_part_of_ticket,
            minimum_risk: task
                .minimum_risk
                .map(|level| host::RiskLevel::from(level).into()),
            priority: host::Priority::from(task.priority).into(),
            depends_on: task.depends_on.into_iter().map(|id| id.0).collect(),
            state: host::TaskState::from(task.state).into(),
            claim: task.claim.map(Into::into),
            is_rejected: task.is_rejected,
            cancelled_dependencies: task
                .cancelled_dependencies
                .into_iter()
                .map(|id| id.0)
                .collect(),
        }
    }
}

impl From<Claim> for host::Claim {
    fn from(claim: Claim) -> Self {
        let progress = claim.progress;
        Self {
            worker: claim.worker,
            stage: progress.stage.map(|stage| host::Stage::from(stage).into()),
            stage_change: progress.change.map(|key| key.to_string()),
            stage_round: progress.round,
            is_worker_silent: claim.is_worker_silent,
            is_stuck: claim.is_stuck,
            is_sent_back: progress.is_sent_back,
            is_approved: claim.approved.is_some(),
        }
    }
}

impl From<Task> for GetTaskResponse {
    fn from(mut task: Task) -> Self {
        let risk_level = task.risk_level();
        let pull_requests = mem::take(&mut task.summary.pull_requests);
        Self {
            risk_level: risk_level.map(|level| host::RiskLevel::from(level).into()),
            changes: task.changes.into_iter().map(Into::into).collect(),
            dropped_changes: task.dropped_changes.into_iter().map(Into::into).collect(),
            verdict: task.verdict.map(Into::into),
            pull_requests: pull_requests.into_iter().map(Into::into).collect(),
            report: task.report.map(Into::into),
            summary: Some(task.summary.into()),
            description: task.description,
            dependencies: task
                .dependencies
                .into_iter()
                .map(|dependency| dependency.task.into())
                .collect(),
            attachments: task.attachments.into_iter().map(Into::into).collect(),
            cancel_reason: task.cancel_reason,
            stuck_reasons: task.stuck_reasons.into_iter().map(Into::into).collect(),
        }
    }
}

fn on_the_wire(path: MatchedPath) -> host::WatchedPathMatch {
    host::WatchedPathMatch {
        pattern: path.pattern,
        label: path.label,
        files: path.files,
        matches: path.matches,
    }
}

impl From<DroppedTaskChange> for host::DroppedChange {
    fn from(change: DroppedTaskChange) -> Self {
        Self {
            worker: change.worker,
            key: change.key,
            values: Some(change.values.into()),
            watched_paths: change.watched_paths.into_iter().map(on_the_wire).collect(),
            all_watched_paths: change.all_watched_paths.try_into().unwrap_or(u32::MAX),
        }
    }
}

impl From<TaskChange> for host::Change {
    fn from(change: TaskChange) -> Self {
        let implemented = change.implemented;
        let is_due_again = implemented.as_ref().is_some_and(|it| it.is_due_again);
        let is_base_unchecked = implemented.as_ref().is_some_and(|it| it.is_base_unchecked);
        let (base, head, watched_paths) = match implemented {
            None => (None, None, Vec::new()),
            Some(it) => (Some(it.base), Some(it.head), it.watched_paths),
        };
        Self {
            worker: change.worker,
            key: change.key,
            values: Some(change.values.into()),
            base,
            head,
            is_due_again,
            is_base_unchecked,
            watched_paths: watched_paths.into_iter().map(on_the_wire).collect(),
            stage: change.stage.map(|stage| host::Stage::from(stage).into()),
            checks: change.checks.map(|checks| host::LatestChecks {
                result: host::ChecksResult::from(checks.result).into(),
                round: checks.round,
                is_current: checks.is_current,
            }),
            reviews: change
                .reviews
                .into_iter()
                .map(|review| host::LatestReview {
                    reviewer: host::Reviewer::from(review.reviewer).into(),
                    result: host::ReviewResult::from(review.result).into(),
                    round: review.round,
                    is_current: review.is_current,
                })
                .collect(),
            required_reviews: change
                .required_reviews
                .into_iter()
                .map(|reviewer| host::Reviewer::from(reviewer).into())
                .collect(),
        }
    }
}

impl From<Verdict> for host::Verdict {
    fn from(verdict: Verdict) -> Self {
        let changes = verdict.changes.into_iter();
        Self {
            worker: verdict.worker,
            recommendation: host::Recommendation::from(verdict.recommendation).into(),
            changes: changes
                .map(|(key, said)| host::ChangeInVerdict {
                    change: key.to_string(),
                    commit: said.commit.map(|commit| commit.to_string()),
                    should_be_read: said.should_be_read,
                    files: said.files,
                })
                .collect(),
            causes: verdict.causes.into_iter().map(Into::into).collect(),
            reasons_attachment_id: verdict.reasons.0,
            id: verdict.id.0,
            feedback_attachment_id: verdict.feedback.map(|feedback| feedback.0),
            approval_dropped_at_ms: verdict.approval_dropped_at.map(Timestamp::as_millisecond),
        }
    }
}

impl From<OpenedPullRequest> for host::PullRequest {
    fn from(opened: OpenedPullRequest) -> Self {
        Self {
            worker: opened.worker,
            change: opened.change,
            url: opened.url,
            branch: opened.branch,
            head: opened.head,
        }
    }
}

impl From<Report> for host::Report {
    fn from(report: Report) -> Self {
        Self {
            worker: report.attachment.worker.unwrap_or_default(),
            attachment_id: report.attachment.id.0,
            commit: report.commit,
            branch: report.branch,
        }
    }
}

impl From<StuckReason> for host::StuckReason {
    fn from(reason: StuckReason) -> Self {
        Self {
            worker: reason.worker,
            at_ms: reason.at.as_millisecond(),
            text: reason.text,
        }
    }
}

impl From<Attachment> for host::Attachment {
    fn from(attachment: Attachment) -> Self {
        Self {
            id: attachment.id.0,
            task_id: attachment.task.0,
            label: host::AttachmentLabel::from(attachment.label).into(),
            worker: attachment.worker,
            change: attachment.change,
        }
    }
}

impl From<FollowUp> for host::FollowUp {
    fn from(follow_up: FollowUp) -> Self {
        Self {
            id: follow_up.id.0,
            task_id: follow_up.task.0,
            worker: follow_up.worker,
            is_dealt_with: follow_up.is_dealt_with,
            became_task_id: follow_up.became.map(|task| task.0),
        }
    }
}

impl From<DroppedUsage> for host::DroppedUsage {
    fn from(dropped: DroppedUsage) -> Self {
        Self {
            worker_id: dropped.worker_id,
            worker: dropped.worker,
            failed: dropped.failed,
            count: dropped.count,
            first_at_ms: dropped.first_at.as_millisecond(),
            last_at_ms: dropped.last_at.as_millisecond(),
        }
    }
}

impl From<RecordedUsage> for host::UsageRow {
    fn from(recorded: RecordedUsage) -> Self {
        let row = recorded.row;
        Self {
            id: recorded.id,
            worker_id: recorded.worker_id,
            worker: recorded.worker,
            requested_at_ms: row.requested_at.as_millisecond(),
            arrived_at_ms: recorded.arrived_at.as_millisecond(),
            session_id: row.session_id,
            request_id: row.request_id,
            model: row.model,
            effort: row.effort,
            speed: row.speed,
            source: row.source,
            skill_name: row.skill_name,
            agent_name: row.agent_name,
            input_tokens: row.input_tokens,
            output_tokens: row.output_tokens,
            cache_read_tokens: row.cache_read_tokens,
            cache_write_tokens: row.cache_write_tokens,
            duration_ms: row.duration_ms,
            estimate_usd_micros: row.estimate_usd_micros,
            project: recorded.project,
            task_id: recorded.task.map(|task| task.0),
            repository: recorded.repository,
            place: host::UsagePlace::from(recorded.spent_on.place).into(),
            change: recorded.spent_on.change.map(|key| key.to_string()),
            round: recorded.spent_on.round,
            brig_worker_version: recorded.brig_worker_version,
            kit_hash: recorded.kit_hash,
        }
    }
}

impl From<TaskUsage> for GetTaskUsageResponse {
    fn from(usage: TaskUsage) -> Self {
        let lines = usage.claims.iter().flat_map(|claim| claim.usage.lines());
        let most = most_to_name(&lines);
        let total = usage.total().to_proto(most);
        let claims = usage.claims.into_iter();
        Self {
            claims: claims.map(|claim| claim.into_proto(most)).collect(),
            total: Some(total),
        }
    }
}

impl UsageUnderClaim {
    fn into_proto(self, most: usize) -> host::UsageOfClaim {
        let claim = self.usage.claim();
        let lines = self.usage.lines().iter();
        host::UsageOfClaim {
            worker_id: self.worker_id,
            worker: self.worker,
            brig_worker_version: self.brig_worker_version,
            kit_hash: self.kit_hash,
            claimed_at_ms: claim.claimed_at.as_millisecond(),
            ended_at_ms: claim.ended_at.map(Timestamp::as_millisecond),
            lines: lines.map(|line| line.to_proto(most)).collect(),
            missed: self.missed.into_iter().map(Into::into).collect(),
        }
    }
}

impl From<RefusalRow> for host::RefusalRow {
    fn from(row: RefusalRow) -> Self {
        Self {
            worker: row.worker,
            kind: host::RefusalRowKind::from(row.kind).into(),
            group: host::RefusalGroup::from(row.kind.group()).into(),
            count: row.count,
            first_at_ms: row.first_at.as_millisecond(),
            last_at_ms: row.last_at.as_millisecond(),
            is_seen: row.is_seen,
            call: row.call,
            reason: row.reason.map(|reason| Refusal::from(reason).to_string()),
            task_id: row.task.map(|task| task.0),
            field: row.field,
        }
    }
}

impl From<HostSideChange> for host::HostSideChange {
    fn from(entry: HostSideChange) -> Self {
        let door = match entry.door {
            Door::Board => host::Door::Board,
            Door::Socket => host::Door::Socket,
        };
        let mut change = entry.change.into();
        if let host_side_change::Change::TaskApproved(approved) = &mut change {
            approved.dropped_at_ms = entry.dropped_at.map(Timestamp::as_millisecond);
        }
        Self {
            at_ms: entry.at.as_millisecond(),
            door: door.into(),
            change: Some(change),
        }
    }
}

impl From<Change> for host_side_change::Change {
    #[expect(
        clippy::too_many_lines,
        reason = "it is one arm for each kind of change"
    )]
    fn from(change: Change) -> Self {
        match change {
            Change::ProjectCreated { name } => Self::ProjectCreated(host::ProjectCreated { name }),
            Change::ProjectRenamed { old_name, new_name } => {
                Self::ProjectRenamed(host::ProjectRenamed { old_name, new_name })
            }
            Change::TaskAdded {
                task_id,
                project,
                title,
            } => Self::TaskAdded(host::TaskAdded {
                task_id,
                project,
                title,
            }),
            Change::TaskEdited(edited) => Self::TaskEdited((*edited).into()),
            Change::WorkerRegistered { name } => Self::WorkerRegistered(WorkerRegistered { name }),
            Change::WorkerConfirmed { name } => Self::WorkerConfirmed(WorkerConfirmed { name }),
            Change::WorkerRemoved { name, task_id } => {
                Self::WorkerRemoved(host::WorkerRemoved { name, task_id })
            }
            Change::RepositoryAdded { name, path } => {
                Self::RepositoryAdded(host::RepositoryAdded { name, path })
            }
            Change::RepositoryEdited(edited) => Self::RepositoryEdited((*edited).into()),
            Change::RepositoryRemoved { name } => {
                Self::RepositoryRemoved(host::RepositoryRemoved { name })
            }
            Change::WatchedPathAdded {
                repository,
                pattern,
                label,
            } => Self::WatchedPathAdded(host::WatchedPathAdded {
                repository,
                pattern,
                label,
            }),
            Change::WatchedPathRemoved {
                repository,
                pattern,
                label,
            } => Self::WatchedPathRemoved(host::WatchedPathRemoved {
                repository,
                pattern,
                label,
            }),
            Change::DefaultWatchedPathSwitchedOff {
                repository,
                pattern,
            } => Self::DefaultWatchedPathSwitchedOff(host::DefaultWatchedPathSwitchedOff {
                repository,
                pattern,
            }),
            Change::DefaultWatchedPathSwitchedOn {
                repository,
                pattern,
            } => Self::DefaultWatchedPathSwitchedOn(host::DefaultWatchedPathSwitchedOn {
                repository,
                pattern,
            }),
            Change::TaskCancelled {
                task_id,
                worker,
                reason,
            } => Self::TaskCancelled(host::TaskCancelled {
                task_id,
                worker,
                reason,
            }),
            Change::TaskReleased {
                task_id,
                worker,
                reason,
            } => Self::TaskReleased(host::TaskReleased {
                task_id,
                worker,
                reason,
            }),
            Change::TaskApproved {
                task_id,
                verdict_id,
                worker,
                commits,
            } => Self::TaskApproved(host::TaskApproved {
                task_id,
                verdict_id,
                worker,
                commits: commits
                    .into_iter()
                    .map(|covered| host::ApprovedCommit {
                        change: covered.change.to_string(),
                        commit: covered.commit.to_string(),
                    })
                    .collect(),
                dropped_at_ms: None,
            }),
            Change::TaskSentBack {
                task_id,
                verdict_id,
                worker,
                attachment_id,
            } => Self::TaskSentBack(host::TaskSentBack {
                task_id,
                verdict_id,
                worker,
                attachment_id,
            }),
            Change::TaskRejected {
                task_id,
                verdict_id,
                worker,
                reason,
            } => Self::TaskRejected(host::TaskRejected {
                task_id,
                verdict_id,
                worker,
                reason,
            }),
            Change::FollowUpMarked {
                follow_up_id,
                task_id,
                became_task_id,
            } => Self::FollowUpMarked(host::FollowUpMarked {
                follow_up_id,
                task_id,
                became_task_id,
            }),
            Change::FollowUpUnmarked {
                follow_up_id,
                task_id,
            } => Self::FollowUpUnmarked(host::FollowUpUnmarked {
                follow_up_id,
                task_id,
            }),
            Change::LeftoverDeleted {
                leftover_id,
                task_id,
            } => Self::LeftoverDeleted(host::LeftoverDeleted {
                leftover_id,
                task_id,
            }),
            Change::GuidanceAdded {
                task_id,
                attachment_id,
            } => Self::GuidanceAdded(host::GuidanceAdded {
                task_id,
                attachment_id,
            }),
        }
    }
}

impl From<EditedTask> for host::TaskEdited {
    fn from(edited: EditedTask) -> Self {
        let level = |level: RiskLevel| host::RiskLevel::from(level).into();
        Self {
            task_id: edited.task_id,
            title: edited.title.map(Into::into),
            description: edited.description.map(Into::into),
            ticket: edited.ticket.map(Into::into),
            is_part_of_ticket: edited
                .is_part_of_ticket
                .map(|Edited { before, after }| host::MarkEdit { before, after }),
            minimum_risk: edited
                .minimum_risk
                .map(|Edited { before, after }| host::RiskLevelEdit {
                    before: before.map(level),
                    after: after.map(level),
                }),
            priority: edited
                .priority
                .map(|Edited { before, after }| host::PriorityEdit {
                    before: host::Priority::from(before).into(),
                    after: host::Priority::from(after).into(),
                }),
            depends_on: edited
                .depends_on
                .map(|Edited { before, after }| host::TaskIdsEdit { before, after }),
            repository: edited.repository.map(Into::into),
        }
    }
}

impl From<EditedRepository> for host::RepositoryEdited {
    fn from(edited: EditedRepository) -> Self {
        Self {
            name: edited.name,
            path: edited.path.map(Into::into),
            github: edited.github.map(Into::into),
            kits: edited
                .kits
                .map(|Edited { before, after }| host::KitsEdit { before, after }),
            setup_script: edited.setup_script.map(Into::into),
            github_token_command: edited.github_token_command.map(Into::into),
        }
    }
}

impl From<Edited<String>> for host::TextEdit {
    fn from(Edited { before, after }: Edited<String>) -> Self {
        Self {
            before: Some(before),
            after: Some(after),
        }
    }
}

impl From<Edited<Option<String>>> for host::TextEdit {
    fn from(Edited { before, after }: Edited<Option<String>>) -> Self {
        Self { before, after }
    }
}

pub fn host_service(
    coordinator: Arc<Coordinator>,
    stopped: watch::Receiver<()>,
) -> Gate<HostServiceServer<Host>, impl Check> {
    let host = Host {
        coordinator,
        stopped,
    };
    Gate::new(HostServiceServer::new(host), check)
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
    use brig_domain::{
        AcceptedMove, ClaimId, ClaimInTime, Downtime, Move, RefusalRowKind, TaskState,
        UsageOfClaim, UsageRow, VerdictId,
    };
    use brig_proto::host::Nothing;
    use brig_proto::host::edit_repository_request::WatchedPathEdit;
    use brig_proto::host::edit_task_request::NewDescription;
    use brig_proto::host::host_service_client::HostServiceClient;
    use brig_proto::{PROTOCOL_VERSION_HEADER, send_protocol_version};
    use prost::Message;
    use tonic::client::Grpc;
    use tonic::codegen::http::uri::PathAndQuery;
    use tonic::transport::Channel;
    use tonic_prost::ProstCodec;

    use super::*;
    use crate::claims::tests::execute;
    use crate::clock::ClockHands;
    use crate::refusals::{Detail, Recorder};
    use crate::server::tests::{self, Served, register_repository};
    use crate::{Clock, Config, Update};

    fn worst_usage_under(id: i64) -> UsageUnderClaim {
        let at = |millisecond| Timestamp::from_millisecond(millisecond).unwrap();
        let mut ends = (1..).map(|minute| at(minute * 60_000));
        let mut moves = Vec::new();
        for change in 0..48 {
            for kind in [Move::Implement, Move::Checks, Move::SelfReview] {
                moves.push(AcceptedMove {
                    kind,
                    change: Some(format!("c{change:031}").try_into().unwrap()),
                    round: Some(1),
                    accepted_at: ends.next().unwrap(),
                    asks_for_review: false,
                    decided_at: None,
                });
            }
        }
        let ended_at = Some(at(145 * 60_000));
        let claim = ClaimInTime::new(ClaimId(id), TaskId(1), at(0), ended_at).with_moves(moves);
        let downtimes: Vec<_> = (0..14_400)
            .map(|number| Downtime {
                from: at(number * 600),
                until: at(number * 600 + 1),
            })
            .collect();
        let missed = claim.missed(&downtimes);
        let mut usage = UsageOfClaim::of(claim);
        for number in 0..20_000 {
            usage.add(UsageRow {
                requested_at: at(number * 430),
                session_id: String::new(),
                request_id: String::new(),
                model: format!("m{number:063}"),
                effort: Some(format!("e{number:063}")),
                speed: String::new(),
                source: String::new(),
                skill_name: Some(format!("s{:063}", number / 3)),
                agent_name: None,
                input_tokens: 100_000_000,
                output_tokens: 100_000_000,
                cache_read_tokens: 100_000_000,
                cache_write_tokens: 100_000_000,
                duration_ms: 0,
                estimate_usd_micros: 1_000_000_000,
            });
        }
        UsageUnderClaim {
            worker_id: id,
            worker: "w".repeat(48),
            brig_worker_version: "v".repeat(64),
            kit_hash: "0".repeat(64),
            usage,
            missed,
        }
    }

    #[test]
    fn a_tasks_usage_fits_in_a_message_whatever_workers_sent() {
        for (claims, most_named) in [(1, 20), (2, 13), (8, 3)] {
            let claims: Vec<_> = (1..=claims).map(worst_usage_under).collect();
            let requests = 20_000 * claims.len() as u64;
            let usage = GetTaskUsageResponse::from(TaskUsage { claims });
            let length = usage.encoded_len();
            assert!(length < 4 * 1024 * 1024, "{length} bytes");
            let total = usage.total.unwrap();
            assert_eq!(total.requests, requests);
            assert_eq!(total.input_tokens, requests * 100_000_000);
            assert_eq!(total.models.len(), most_named);
            assert_eq!(total.more_models, 20_000 - most_named as u64);
            let lines = usage.claims.iter().flat_map(|claim| &claim.lines);
            let counted = lines.map(|line| line.spent.as_ref().unwrap().requests);
            assert_eq!(counted.sum::<u64>(), requests);
            let missed = usage.claims.iter().flat_map(|claim| &claim.missed);
            assert!(missed.clone().count() <= 145 * usage.claims.len());
        }
    }

    fn busy(number: i64, standing: WorkerStanding) -> Worker {
        Worker {
            name: format!("ada-{number}"),
            repository_name: None,
            brig_worker_version: "0.1.0".into(),
            kit_hash: "0".repeat(64),
            kits: None,
            standing,
            last_check_in_at: None,
            quiet_for: None,
            is_listening: false,
            pane: PaneStanding::NoPane,
            port: 24_801,
            task: None,
            is_silent: false,
            idle_for: None,
        }
    }

    #[test]
    fn what_needs_the_operator_is_cut_to_the_first_20_of_each_kind_and_counted() {
        let waiting = (1..=200).map(|id| WaitingTask {
            id: TaskId(id),
            title: "x".repeat(200),
            project: "web".into(),
            state: TaskState::WaitingForReview,
            waits_since: None,
            worker: format!("ada-{id}"),
            is_stuck: false,
            is_worker_silent: false,
        });
        let silent = (1..=30).map(|number| Worker {
            task: Some(TaskId(number)),
            is_silent: true,
            ..busy(number, WorkerStanding::Live)
        });
        let taken = (31..=71).map(|number| busy(number, WorkerStanding::PortTaken(24_801)));
        let free = (72..=92).map(|number| busy(number, WorkerStanding::Live));
        let removed = [busy(93, WorkerStanding::Removed)];
        let overview = Overview {
            waiting: waiting.collect(),
            workers: silent.chain(taken).chain(free).chain(removed).collect(),
            unseen_refusals: 300,
        };
        let needs_you = host::NeedsYou::from(&overview);
        let ids: Vec<_> = needs_you.tasks.iter().map(|task| task.id).collect();
        assert_eq!(ids, (1..=20).collect::<Vec<_>>());
        let named = [
            needs_you.silent_workers.len(),
            needs_you.unavailable_workers.len(),
        ];
        assert_eq!(named, [20, 20]);
        let all = [
            needs_you.all_tasks,
            needs_you.all_silent_workers,
            needs_you.all_unavailable_workers,
            needs_you.unseen_refusals,
        ];
        assert_eq!(all, [200, 30, 41, 300]);
        let counts = host::Counts::from(&overview);
        assert_eq!(counts.free_workers.len(), 20);
        let all = [
            counts.waiting_for_you,
            counts.all_free_workers,
            counts.unseen_refusals,
        ];
        assert_eq!(all, [200, 21, 300]);
    }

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
        assert_eq!(answer.needs_you, Some(host::NeedsYou::default()));
        assert_eq!(answer.counts, Some(host::Counts::default()));
    }

    fn refuse(coordinator: &Arc<Coordinator>, worker: i64, kind: RefusalRowKind) {
        let recorder = Recorder::new(Arc::clone(coordinator), worker);
        recorder.record(kind, Detail::default());
    }

    async fn with_one_written_refusal() -> (Served, ClockHands, i64) {
        let (time, clock) = Clock::set_at(Timestamp::UNIX_EPOCH);
        let served = Served::new(clock).await;
        let coordinator = &served.coordinator;
        let ada = coordinator.register_worker(tests::new_worker("ada"), Door::Socket);
        let ada = ada.await.unwrap().worker;
        let mut updates = coordinator.updates();
        refuse(coordinator, ada, RefusalRowKind::Identity);
        while updates.next().await != Some(Update::Refusals) {}
        (served, time, ada)
    }

    async fn status_of(served: &Served) -> GetStatusResponse {
        let channel = served.host_channel().await;
        let mut client = HostServiceClient::with_interceptor(channel, send_protocol_version);
        let answer = client.get_status(GetStatusRequest {}).await;
        answer.unwrap().into_inner()
    }

    #[tokio::test]
    async fn get_status_counts_a_refusal_of_this_moment() {
        let (served, _time, ada) = with_one_written_refusal().await;
        refuse(&served.coordinator, ada, RefusalRowKind::NotAllowed);
        let answer = status_of(&served).await;
        assert_eq!(answer.needs_you.unwrap().unseen_refusals, 2);
        assert_eq!(answer.needs_you_failure, None);
    }

    #[tokio::test]
    async fn a_database_that_gives_no_turn_to_write_costs_get_status_only_the_newest_refusals() {
        let (served, _time, ada) = with_one_written_refusal().await;
        let pool = served.coordinator.store.pool();
        let _lock = pool.begin_with("BEGIN IMMEDIATE").await.unwrap();
        refuse(&served.coordinator, ada, RefusalRowKind::NotAllowed);
        let answer = status_of(&served).await;
        assert_eq!(answer.needs_you.unwrap().unseen_refusals, 1);
        let failure = "could not write to the database: the Coordinator's log says why";
        assert_eq!(answer.needs_you_failure.unwrap(), failure);
    }

    #[tokio::test]
    #[expect(
        clippy::disallowed_methods,
        reason = "this ends a test that nothing else would end"
    )]
    async fn get_status_waits_only_a_moment_for_a_turn_to_read() {
        let served = Served::new(Clock::system()).await;
        let pool = served.coordinator.store.reading_pool();
        let mut held = Vec::new();
        for _ in 0..pool.options().get_max_connections() {
            held.push(pool.acquire().await.unwrap());
        }
        let answer = timeout(Duration::from_secs(15), status_of(&served)).await;
        let answer = answer.unwrap();
        assert_eq!(answer.needs_you, None);
        assert!(answer.needs_you_failure.is_some());
    }

    #[tokio::test]
    async fn a_database_that_cannot_be_read_leaves_get_status_what_is_in_memory() {
        let served = Served::new(Clock::system()).await;
        execute(&served.coordinator, "ALTER TABLE refusals RENAME TO gone").await;
        let answer = status_of(&served).await;
        assert_eq!(answer.version, crate::VERSION);
        assert!(answer.uptime_ms.is_some());
        assert_ne!(answer.alert_command, 0);
        assert_eq!((answer.needs_you, answer.counts), (None, None));
        let failure = "could not read the database: the Coordinator's log says why";
        assert_eq!(answer.needs_you_failure.unwrap(), failure);
    }

    #[tokio::test]
    async fn the_uptime_follows_the_injected_clock_and_is_never_less_than_nothing() {
        let (time, clock) = Clock::set_at(Timestamp::constant(1_000, 0));
        let served = Served::new(clock).await;
        let channel = served.host_channel().await;
        let mut client = HostServiceClient::with_interceptor(channel, send_protocol_version);
        for (second, uptime_ms) in [(1_000, 0), (2_200, 1_200_000), (900, 0)] {
            time.set(Timestamp::constant(second, 0));
            let answer = client.get_status(GetStatusRequest {}).await.unwrap();
            assert_eq!(answer.into_inner().uptime_ms, Some(uptime_ms));
        }
    }

    #[tokio::test]
    async fn a_repository_has_at_most_200_watched_paths_of_its_own() {
        let served = Served::new(Clock::system()).await;
        register_repository(&served.coordinator, "brig").await;
        let channel = served.host_channel().await;
        let mut client = HostServiceClient::with_interceptor(channel, send_protocol_version);
        let edit = |edit| EditRepositoryRequest {
            name: "brig".into(),
            watched_path_edit: Some(edit),
            ..Default::default()
        };
        let add = |number: i32| {
            edit(WatchedPathEdit::Add(host::WatchedPath {
                pattern: format!("{number}/**"),
                label: "Mine".into(),
            }))
        };
        for number in 1..=200 {
            client.edit_repository(add(number)).await.unwrap();
        }
        let refusal = client.edit_repository(add(201)).await.unwrap_err();
        assert_eq!(refusal.code(), Code::ResourceExhausted);
        let taken = client.edit_repository(add(200)).await.unwrap_err();
        assert_eq!(taken.code(), Code::AlreadyExists);
        let remove = || edit(WatchedPathEdit::Remove("1/**".into()));
        client.edit_repository(remove()).await.unwrap();
        let gone = client.edit_repository(remove()).await.unwrap_err();
        assert_eq!(gone.code(), Code::NotFound);
        client.edit_repository(add(201)).await.unwrap();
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
        let (time, clock) = Clock::set_at(Timestamp::constant(1, 0));
        let served = Served::new(clock).await;
        let channel = served.host_channel().await;
        let mut client = HostServiceClient::with_interceptor(channel, send_protocol_version);
        let create = |name: &str| CreateProjectRequest { name: name.into() };
        let rename = |old_name: &str, new_name: &str| RenameProjectRequest {
            old_name: old_name.into(),
            new_name: new_name.into(),
        };
        client.create_project(create("web")).await.unwrap();
        time.set(Timestamp::constant(2, 0));
        client.create_project(create("api")).await.unwrap();
        time.set(Timestamp::constant(3, 0));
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
            let request = GetHistoryRequest {
                since_ms,
                task_id: None,
            };
            let history = client.get_history(request).await.unwrap().into_inner();
            assert_eq!(history.changes, changes[left_out..], "{since_ms:?}");
        }
        let since_ms = Some(i64::MAX);
        let refusal = client
            .get_history(GetHistoryRequest {
                since_ms,
                task_id: None,
            })
            .await;
        let refusal = refusal.unwrap_err();
        assert_eq!(refusal.code(), Code::InvalidArgument);
        let detail = Refusal::from_status(&refusal);
        assert_eq!(detail, Some(Refusal::of_field("since_ms")));
    }

    fn new_worker(name: Option<&str>) -> RegisterWorkerRequest {
        RegisterWorkerRequest {
            name: name.map(Into::into),
            brig_worker_version: "0.1.0".into(),
            kit_hash: "0f".repeat(32),
            repository: None,
            kits: vec!["org/one:1".into()],
        }
    }

    #[tokio::test]
    async fn every_change_to_a_worker_is_recorded_and_a_refusal_is_not() {
        let served = Served::new(Clock::set_at(Timestamp::constant(1, 0)).1).await;
        let channel = served.host_channel().await;
        let mut client = HostServiceClient::with_interceptor(channel, send_protocol_version);
        let confirm = |name: &str| ConfirmWorkerRequest { name: name.into() };
        let remove = |name: &str| RemoveWorkerRequest {
            name: name.into(),
            is_forced: false,
            id: None,
        };

        let ada = client.register_worker(new_worker(Some("ada"))).await;
        let ada = ada.unwrap().into_inner();
        let unnamed = client.register_worker(new_worker(None)).await;
        let unnamed = unnamed.unwrap().into_inner();
        assert_eq!((&*ada.name, &*unnamed.name), ("ada", "research-1"));
        assert_eq!(ada.token.len(), 64);
        assert_ne!(ada.port, unnamed.port);
        for _ in 0..2 {
            client.confirm_worker(confirm("ada")).await.unwrap();
        }
        let removed = client.remove_worker(remove("research-1")).await.unwrap();
        let id = removed.into_inner().id;
        assert_eq!(id, unnamed.id);
        let free = |id| FreeWorkerNameRequest { id };
        client.free_worker_name(free(id)).await.unwrap();
        let refusal = client.free_worker_name(free(ada.id)).await.unwrap_err();
        assert_eq!(refusal.code(), Code::NotFound);

        for (request, code) in [
            (new_worker(Some("ada")), Code::AlreadyExists),
            (new_worker(Some("Ada")), Code::InvalidArgument),
        ] {
            let refusal = client.register_worker(request).await.unwrap_err();
            assert_eq!(refusal.code(), code);
        }
        let refusal = client.confirm_worker(confirm("research-1")).await;
        assert_eq!(refusal.unwrap_err().code(), Code::NotFound);
        for (name, code) in [
            ("Ada", Code::InvalidArgument),
            ("research-1", Code::NotFound),
        ] {
            let refusal = client.remove_worker(remove(name)).await.unwrap_err();
            assert_eq!(refusal.code(), code, "{name}");
        }
        let listed = client.list_workers(ListWorkersRequest {}).await.unwrap();
        let expected = host::Worker {
            name: "ada".into(),
            brig_worker_version: "0.1.0".into(),
            kit_hash: "0f".repeat(32),
            kits: Some(host::Kits {
                kits: vec!["org/one:1".into()],
            }),
            idle_ms: Some(0),
            standing: host::WorkerStanding::Live.into(),
            port: ada.port,
            pane: host::PaneStanding::NotKnownYet.into(),
            ..Default::default()
        };
        assert_eq!(listed.into_inner().workers, [expected]);

        let (ada, unnamed) = (|| ada.name.clone(), || unnamed.name.clone());
        let changes = [
            Change::WorkerRegistered { name: ada() },
            Change::WorkerRegistered { name: unnamed() },
            Change::WorkerConfirmed { name: ada() },
            Change::WorkerRemoved {
                name: unnamed(),
                task_id: None,
            },
        ]
        .map(|change| host::HostSideChange {
            at_ms: 1_000,
            door: host::Door::Socket.into(),
            change: Some(change.into()),
        });
        let history = client.get_history(GetHistoryRequest::default()).await;
        assert_eq!(history.unwrap().into_inner().changes, changes);
    }

    #[test]
    fn a_full_range_of_ports_is_not_the_coordinators_fault() {
        let refusal = not_registered(RegisterWorkerError::NoFreePort(1..=2));
        assert_eq!(refusal.code(), Code::ResourceExhausted);
        assert_eq!(refusal.message(), "no port from 1 to 2 is free");
    }

    fn new_task(project: &str, title: &str, depends_on: &[i64]) -> host::NewTask {
        host::NewTask {
            project: project.into(),
            kind: host::TaskKind::Report.into(),
            title: title.into(),
            description: Some("What is there?".into()),
            depends_on: depends_on.into(),
            ..Default::default()
        }
    }

    fn keyed(key: &str, task: host::NewTask) -> host::NewTask {
        host::NewTask {
            key: Some(key.into()),
            ..task
        }
    }

    #[tokio::test]
    async fn tasks_are_added_all_or_none_and_each_is_recorded() {
        let served = Served::new(Clock::set_at(Timestamp::constant(1, 0)).1).await;
        let channel = served.host_channel().await;
        let mut client = HostServiceClient::with_interceptor(channel, send_protocol_version);
        for name in ["web", "api"] {
            let name = name.into();
            let request = CreateProjectRequest { name };
            client.create_project(request).await.unwrap();
        }
        let tasks = vec![
            keyed("one", new_task("api", "One", &[])),
            keyed("two", new_task("web", "Two", &[])),
        ];
        let added = client.add_tasks(AddTasksRequest { tasks }).await.unwrap();
        assert_eq!(added.into_inner().ids, [1, 2]);

        let in_repository = |kind: host::TaskKind, repository: Option<&str>| host::NewTask {
            kind: kind.into(),
            repository: repository.map(Into::into),
            ..new_task("web", "Refused", &[])
        };
        for (refused, code, reason) in [
            (
                new_task("site", "Refused", &[]),
                Code::NotFound,
                "there is no Project named `site`",
            ),
            (
                new_task("web", "Refused", &[2, 99]),
                Code::NotFound,
                "there is no Task 99",
            ),
            (
                new_task("web", "Refused", &[3]),
                Code::NotFound,
                "there is no Task 3",
            ),
            (
                new_task("web", "Refused", &[1]),
                Code::InvalidArgument,
                "Task 1 is not in the Project `web`, so no Task there can depend on it",
            ),
            (
                in_repository(host::TaskKind::Report, Some("brig")),
                Code::NotFound,
                "there is no Repository named `brig`",
            ),
            (
                in_repository(host::TaskKind::PullRequest, Some("brig")),
                Code::NotFound,
                "there is no Repository named `brig`",
            ),
            (
                in_repository(host::TaskKind::PullRequest, None),
                Code::InvalidArgument,
                "`repository` is missing: a pull-request Task names the one it is worked in",
            ),
            (
                new_task("web", "", &[]),
                Code::InvalidArgument,
                "`title` is not a title: a title is one line of 1 to 200 bytes",
            ),
        ] {
            let tasks = vec![refused.clone()];
            let refusal = client.add_tasks(AddTasksRequest { tasks }).await;
            let refusal = refusal.unwrap_err();
            assert_eq!((refusal.code(), refusal.message()), (code, reason));

            let good = keyed("good", new_task("web", "Good", &[2]));
            let tasks = vec![good, keyed("bad", refused)];
            let refusal = client.add_tasks(AddTasksRequest { tasks }).await;
            let refusal = refusal.unwrap_err();
            let reason = format!("Task `bad`: {reason}");
            assert_eq!((refusal.code(), refusal.message()), (code, &*reason));
        }

        let listed = client.list_tasks(ListTasksRequest::default()).await;
        let titles = listed.unwrap().into_inner().tasks;
        let titles: Vec<_> = titles.iter().map(|task| task.title.as_str()).collect();
        assert_eq!(titles, ["One", "Two"]);
        let projects = client.list_projects(ListProjectsRequest {}).await.unwrap();
        assert_eq!(projects.into_inner().projects.len(), 2);

        let added = |task_id: i64, project: &str, title: &str| host::HostSideChange {
            at_ms: 1_000,
            door: host::Door::Socket.into(),
            change: Some(host_side_change::Change::TaskAdded(host::TaskAdded {
                task_id,
                project: project.into(),
                title: title.into(),
            })),
        };
        let (one, two) = (added(1, "api", "One"), added(2, "web", "Two"));
        let history = client.get_history(GetHistoryRequest::default()).await;
        let changes = history.unwrap().into_inner().changes;
        assert_eq!(changes[2..], [one, two.clone()]);
        for (since_ms, expected) in [(None, vec![two]), (Some(1_001), vec![])] {
            let task_id = Some(2);
            let request = GetHistoryRequest { since_ms, task_id };
            let history = client.get_history(request).await.unwrap();
            assert_eq!(history.into_inner().changes, expected);
        }
    }

    #[tokio::test]
    async fn a_task_that_cannot_be_cancelled_or_released_is_refused() {
        let served = Served::new(Clock::system()).await;
        let channel = served.host_channel().await;
        let mut client = HostServiceClient::with_interceptor(channel, send_protocol_version);
        let name = "web".into();
        let created = client.create_project(CreateProjectRequest { name }).await;
        created.unwrap();
        let tasks = vec![
            keyed("one", new_task("web", "One", &[])),
            keyed("two", new_task("web", "Two", &[])),
        ];
        client.add_tasks(AddTasksRequest { tasks }).await.unwrap();
        let cancel = |id, reason: Option<&str>| CancelTaskRequest {
            id,
            reason: reason.map(Into::into),
        };
        let release = |id, reason: Option<&str>| ReleaseTaskRequest {
            id,
            reason: reason.map(Into::into),
        };
        client.cancel_task(cancel(1, None)).await.unwrap();
        let too_long = "x".repeat(2_001);
        let not_a_reason = "`reason` is not a reason: a reason is text of 1 to 2000 bytes";
        for (id, reason, code, message) in [
            (
                1,
                None,
                Code::FailedPrecondition,
                "Task 1 is cancelled already, and that is final",
            ),
            (99, None, Code::NotFound, "there is no Task 99"),
            (2, Some(""), Code::InvalidArgument, not_a_reason),
            (2, Some(&*too_long), Code::InvalidArgument, not_a_reason),
        ] {
            let refusal = client.cancel_task(cancel(id, reason)).await.unwrap_err();
            assert_eq!((refusal.code(), refusal.message()), (code, message));
        }
        for (id, reason, code, message) in [
            (
                2,
                None,
                Code::FailedPrecondition,
                "Task 2 is ready, and only a claimed Task can be released",
            ),
            (99, None, Code::NotFound, "there is no Task 99"),
            (2, Some(&*too_long), Code::InvalidArgument, not_a_reason),
        ] {
            let refusal = client.release_task(release(id, reason)).await.unwrap_err();
            assert_eq!((refusal.code(), refusal.message()), (code, message));
        }
        let state = Some(host::TaskState::Cancelled.into());
        let request = ListTasksRequest {
            state,
            ..Default::default()
        };
        let listed = client.list_tasks(request).await.unwrap().into_inner().tasks;
        let ids: Vec<_> = listed.iter().map(|task| task.id).collect();
        assert_eq!(ids, [1]);
    }

    fn depending(id: i64, depends_on: &[i64], no_longer_depends_on: &[i64]) -> EditTaskRequest {
        EditTaskRequest {
            id,
            depends_on: depends_on.into(),
            no_longer_depends_on: no_longer_depends_on.into(),
            ..Default::default()
        }
    }

    #[tokio::test]
    async fn an_edit_that_breaks_a_rule_of_the_fields_names_the_field() {
        let served = Served::new(Clock::system()).await;
        let channel = served.host_channel().await;
        let mut client = HostServiceClient::with_interceptor(channel, send_protocol_version);
        let name = "web".into();
        let created = client.create_project(CreateProjectRequest { name }).await;
        created.unwrap();
        let tasks = vec![new_task("web", "One", &[])];
        client.add_tasks(AddTasksRequest { tasks }).await.unwrap();
        for (edit, field) in [
            (
                EditTaskRequest {
                    id: 1,
                    title: Some("Not kept".into()),
                    new_description: Some(NewDescription::NoDescription(Nothing {})),
                    ..Default::default()
                },
                "description",
            ),
            (
                EditTaskRequest {
                    id: 1,
                    title: Some(String::new()),
                    ..Default::default()
                },
                "title",
            ),
            (
                EditTaskRequest {
                    id: 1,
                    is_part_of_ticket: Some(true),
                    ..Default::default()
                },
                "is_part_of_ticket",
            ),
        ] {
            let refusal = client.edit_task(edit).await.unwrap_err();
            assert_eq!(refusal.code(), Code::InvalidArgument);
            let detail = Refusal::from_status(&refusal);
            assert_eq!(detail, Some(Refusal::of_field(field)));
        }
        let task = client.get_task(GetTaskRequest { id: 1 }).await.unwrap();
        assert_eq!(task.into_inner().summary.unwrap().title, "One");
    }

    #[tokio::test]
    async fn an_edit_of_the_dependencies_that_is_refused_changes_nothing() {
        let served = Served::new(Clock::system()).await;
        let channel = served.host_channel().await;
        let mut client = HostServiceClient::with_interceptor(channel, send_protocol_version);
        for name in ["web", "api"] {
            let name = name.into();
            let request = CreateProjectRequest { name };
            client.create_project(request).await.unwrap();
        }
        let tasks = vec![
            keyed("one", new_task("web", "One", &[])),
            keyed("two", new_task("web", "Two", &[1])),
            keyed("three", new_task("web", "Three", &[2])),
            keyed("four", new_task("api", "Four", &[])),
        ];
        for task in tasks {
            let tasks = vec![task];
            client.add_tasks(AddTasksRequest { tasks }).await.unwrap();
        }
        let request = ListTasksRequest::default;
        let listed = client.list_tasks(request()).await.unwrap().into_inner();
        let recorded = client.get_history(GetHistoryRequest::default()).await;
        let recorded = recorded.unwrap().into_inner();

        for (edit, code, message) in [
            (
                depending(99, &[], &[]),
                Code::NotFound,
                "there is no Task 99",
            ),
            (
                depending(3, &[1, 99], &[]),
                Code::NotFound,
                "there is no Task 99",
            ),
            (
                depending(3, &[], &[99]),
                Code::NotFound,
                "there is no Task 99",
            ),
            (
                depending(3, &[], &[1]),
                Code::InvalidArgument,
                "Task 3 does not depend on Task 1",
            ),
            (
                depending(3, &[4], &[]),
                Code::InvalidArgument,
                "Task 4 is not in the Project `web`, so no Task there can depend on it",
            ),
            (
                depending(1, &[1], &[]),
                Code::InvalidArgument,
                "Task 1 cannot depend on Task 1: that makes a cycle",
            ),
            (
                depending(1, &[2], &[]),
                Code::InvalidArgument,
                "Task 1 cannot depend on Task 2: that makes a cycle",
            ),
            (
                depending(1, &[3], &[]),
                Code::InvalidArgument,
                "Task 1 cannot depend on Task 3: that makes a cycle",
            ),
            (
                depending(2, &[3], &[1]),
                Code::InvalidArgument,
                "Task 2 cannot depend on Task 3: that makes a cycle",
            ),
        ] {
            let refusal = client.edit_task(edit).await.unwrap_err();
            assert_eq!((refusal.code(), refusal.message()), (code, message));
        }

        client.edit_task(depending(3, &[2], &[])).await.unwrap();
        client.edit_task(depending(3, &[], &[])).await.unwrap();
        let after = client.list_tasks(request()).await.unwrap().into_inner();
        assert_eq!(after, listed);
        let after = client.get_history(GetHistoryRequest::default()).await;
        assert_eq!(after.unwrap().into_inner(), recorded);

        client.edit_task(depending(2, &[], &[1])).await.unwrap();
        client.edit_task(depending(1, &[3], &[])).await.unwrap();
        let after = client.list_tasks(request()).await.unwrap().into_inner();
        let dependencies: Vec<_> = after
            .tasks
            .into_iter()
            .map(|task| task.depends_on)
            .collect();
        assert_eq!(dependencies, [vec![3], vec![], vec![2], vec![]]);
    }

    #[tokio::test]
    async fn tasks_of_one_call_depend_on_each_other_by_key() {
        let served = Served::new(Clock::system()).await;
        let channel = served.host_channel().await;
        let mut client = HostServiceClient::with_interceptor(channel, send_protocol_version);
        let name = "web".into();
        let request = CreateProjectRequest { name };
        client.create_project(request).await.unwrap();
        let tasks = vec![new_task("web", "There already", &[])];
        client.add_tasks(AddTasksRequest { tasks }).await.unwrap();

        let depending = |key: &str, depends_on: &[i64], keys: &[&str]| host::NewTask {
            depends_on_keys: keys.iter().map(|&key| key.into()).collect(),
            ..keyed(key, new_task("web", key, depends_on))
        };
        let tasks = vec![
            depending("last", &[1], &["middle", "first"]),
            depending("middle", &[], &["first"]),
            depending("first", &[], &[]),
        ];
        let added = client.add_tasks(AddTasksRequest { tasks }).await.unwrap();
        assert_eq!(added.into_inner().ids, [2, 3, 4]);
        let listed = client.list_tasks(ListTasksRequest::default()).await;
        let listed = listed.unwrap().into_inner().tasks;
        let dependencies: Vec<_> = listed.into_iter().map(|task| task.depends_on).collect();
        assert_eq!(dependencies, [vec![], vec![1, 3, 4], vec![4], vec![]]);
    }

    #[tokio::test]
    async fn the_longest_cycle_there_can_be_is_told_in_full() {
        let served = Served::new(Clock::system()).await;
        let channel = served.host_channel().await;
        let mut client = HostServiceClient::with_interceptor(channel, send_protocol_version);
        let key = |number: usize| format!("k{number:047}");
        let tasks = (0..200).map(|number| host::NewTask {
            depends_on_keys: vec![key((number + 1) % 200)],
            ..keyed(&key(number), new_task("web", "Look", &[]))
        });
        let tasks = tasks.collect();
        let refusal = client.add_tasks(AddTasksRequest { tasks }).await;
        let refusal = refusal.unwrap_err();
        assert_eq!(refusal.code(), Code::InvalidArgument);
        assert!(refusal.message().ends_with(&key(0)));
        assert_eq!(
            Refusal::from_status(&refusal),
            Some(Refusal::of_field("depends_on_keys"))
        );
    }

    #[tokio::test]
    async fn a_decision_that_is_not_taken_says_why_by_its_code() {
        let served = Served::new(Clock::system()).await;
        let channel = served.host_channel().await;
        let mut client = HostServiceClient::with_interceptor(channel, send_protocol_version);
        let name = "web".into();
        let created = client.create_project(CreateProjectRequest { name }).await;
        created.unwrap();
        let tasks = vec![new_task("web", "One", &[])];
        client.add_tasks(AddTasksRequest { tasks }).await.unwrap();
        for (id, text, code) in [
            (1, "- Name it", Code::FailedPrecondition),
            (1, " ", Code::InvalidArgument),
            (9, "- Name it", Code::NotFound),
        ] {
            let (verdict_id, text) = (1, text.to_owned());
            let reason = Some(text.clone());
            let sent = client
                .send_back(SendBackRequest {
                    id,
                    verdict_id,
                    text,
                })
                .await;
            assert_eq!(sent.unwrap_err().code(), code);
            let rejected = client
                .reject(RejectRequest {
                    id,
                    verdict_id,
                    reason,
                })
                .await;
            assert_eq!(rejected.unwrap_err().code(), code);
        }
        let older = ChangeError::NotTheCurrentVerdict {
            task: TaskId(1),
            answered: VerdictId(1),
            current: VerdictId(2),
        };
        let not_built = ChangeError::NotBuilt {
            task: TaskId(1),
            verdict: VerdictId(1),
            change: "api".to_owned().try_into().unwrap(),
        };
        for refused in [older, not_built] {
            assert_eq!(code_of(&refused), Code::FailedPrecondition);
        }
    }

    #[tokio::test]
    async fn the_socket_has_no_call_that_approves_or_marks_refusals_seen() {
        let served = Served::new(Clock::system()).await;
        for name in [
            "Approve",
            "ApproveTask",
            "TaskApproved",
            "MarkRefusals",
            "MarkRefusalsSeen",
        ] {
            let path = format!("/brig.host.v1.HostService/{name}");
            let mut client = Grpc::new(served.host_channel().await);
            client.ready().await.unwrap();
            let mut request = Request::new(RejectRequest {
                id: 1,
                verdict_id: 1,
                reason: None,
            });
            let headers = request.metadata_mut();
            headers.insert(PROTOCOL_VERSION_HEADER, PROTOCOL_VERSION.into());
            let codec = ProstCodec::<RejectRequest, GetStatusResponse>::default();
            let path = path.parse::<PathAndQuery>().unwrap();
            let answer = client.unary(request, path, codec).await;
            assert_eq!(answer.unwrap_err().code(), Code::Unimplemented);
        }
    }

    #[tokio::test]
    async fn guidance_is_recorded_and_a_refusal_is_not() {
        let config = Config {
            attachment_bytes: 65_536,
            ..Config::default()
        };
        let clock = Clock::set_at(Timestamp::constant(1, 0)).1;
        let served = Served::configured(clock, config).await;
        let channel = served.host_channel().await;
        let mut client = HostServiceClient::with_interceptor(channel, send_protocol_version);
        let name = "web".into();
        let created = client.create_project(CreateProjectRequest { name }).await;
        created.unwrap();
        let tasks = vec![new_task("web", "One", &[]), new_task("web", "Two", &[])];
        for task in tasks {
            let tasks = vec![task];
            client.add_tasks(AddTasksRequest { tasks }).await.unwrap();
        }
        let cancel = CancelTaskRequest {
            id: 2,
            reason: None,
        };
        client.cancel_task(cancel).await.unwrap();
        let guide = |id, text: &str| AddGuidanceRequest {
            id,
            text: text.into(),
        };
        let longest = "x".repeat(65_536);
        let added = client.add_guidance(guide(1, &longest)).await.unwrap();
        assert_eq!(added.into_inner().attachment_id, 1);
        for (request, code) in [
            (guide(1, &"x".repeat(65_537)), Code::InvalidArgument),
            (guide(1, " "), Code::InvalidArgument),
            (guide(2, "- Late"), Code::FailedPrecondition),
            (guide(9, "- Nobody"), Code::NotFound),
        ] {
            let refusal = client.add_guidance(request).await.unwrap_err();
            assert_eq!(refusal.code(), code);
        }
        let read = client.get_attachment(GetAttachmentRequest { id: 1 }).await;
        let read = read.unwrap().into_inner();
        assert_eq!(read.text, longest);
        assert_eq!(read.attachment.unwrap().worker, None);
        for (task_id, expected) in [(1, 2), (2, 2)] {
            let request = GetHistoryRequest {
                since_ms: None,
                task_id: Some(task_id),
            };
            let history = client.get_history(request).await.unwrap().into_inner();
            assert_eq!(history.changes.len(), expected);
            let guided = Change::GuidanceAdded {
                task_id: 1,
                attachment_id: 1,
            };
            let guided = Some(guided.into());
            let is_last = history.changes[1].change == guided;
            assert_eq!(is_last, task_id == 1);
        }
    }

    #[tokio::test]
    async fn reading_what_does_not_exist_is_not_found() {
        let served = Served::new(Clock::system()).await;
        let channel = served.host_channel().await;
        let mut client = HostServiceClient::with_interceptor(channel, send_protocol_version);
        for id in [0, 1, -1] {
            let refusal = client.get_task(GetTaskRequest { id }).await.unwrap_err();
            assert_eq!(refusal.code(), Code::NotFound);
            let request = GetHistoryRequest {
                since_ms: None,
                task_id: Some(id),
            };
            let refusal = client.get_history(request).await.unwrap_err();
            assert_eq!(refusal.code(), Code::NotFound);
        }
        let request = ListTasksRequest {
            project: Some("web".into()),
            ..Default::default()
        };
        let refusal = client.list_tasks(request).await.unwrap_err();
        assert_eq!(refusal.code(), Code::NotFound);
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
        let listed = client.list_tasks(ListTasksRequest::default()).await;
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
