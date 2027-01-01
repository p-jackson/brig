use std::convert::Infallible;
use std::error::Error;
use std::sync::Arc;
use std::time::Duration;

use brig_domain::{
    AttachmentId, Malformed, NewAttachment, NewDeclaration, NewMove, NewStuckReason, NewWait,
    Progress, TaskId,
};
use brig_proto::otlp::logs_service_server::LogsServiceServer;
use brig_proto::worker::attachment_service_server::{AttachmentService, AttachmentServiceServer};
use brig_proto::worker::worker_service_server::{WorkerService, WorkerServiceServer};
use brig_proto::worker::{
    self, AddAttachmentRequest, AddAttachmentResponse, CheckInRequest, CheckInResponse,
    ChecksRequest, ChecksResponse, ConfirmStartRequest, ConfirmStartResponse, DeclareRequest,
    DeclareResponse, GetAttachmentRequest, GetAttachmentResponse, GetTaskRequest, GetTaskResponse,
    HeldTask, HelloRequest, HelloResponse, ImplementRequest, ImplementResponse,
    ListProjectTasksRequest, ListProjectTasksResponse, NextTaskRequest, NextTaskResponse, NoTask,
    OpenedRequest, OpenedResponse, PlanRequest, PlanResponse, Refusal, RefusalReason,
    ReportRequest, ReportResponse, ResumeRequest, ResumeResponse, SelfReviewRequest,
    SelfReviewResponse, StuckRequest, StuckResponse, TaskTitle, VerdictRequest, VerdictResponse,
    WaitEnd, WaitRequest, WaitResponse, next_task_response,
};
use tokio::sync::watch;
use tonic::body::Body;
use tonic::codegen::{BoxFuture, Context, Poll, Service, http};
use tonic::server::NamedService;
use tonic::{Request, Response, Status};

use crate::call_rate::CallRate;
use crate::claims::{ClaimEnd, LostTask, Standing, WorkerCallError};
use crate::gate::{Check, Gate, Recorded, worker_check};
use crate::refusals::{AboutTask, Recorder};
use crate::server::hold;
use crate::usage::UsageDoor;
use crate::waiting::Waited;
use crate::worker_port::WorkerPort;
use crate::workers::to_its_end;
use crate::{
    Approved, Attachment, Coordinator, Dependency, DroppedTaskChange, OpenedPullRequest, Task,
    TaskChange, TaskSummary,
};

const LONGEST_MESSAGE: usize = 64 * 1024;
const UPLOAD_BESIDES_THE_TEXT: u32 = 16 * 1024;
const LONGEST_EXPORT: usize = 1024 * 1024;
const EXPORTS_AT_ONCE: u32 = 20;
const BETWEEN_EXPORTS: Duration = Duration::from_secs(1);

pub struct Caller {
    pub coordinator: Arc<Coordinator>,
    pub worker: i64,
    pub worker_name: String,
    pub repository_name: Option<String>,
    pub stopped: watch::Receiver<()>,
}

#[tonic::async_trait]
#[deny(clippy::missing_trait_methods)]
impl WorkerService for Caller {
    async fn hello(&self, _: Request<HelloRequest>) -> Result<Response<HelloResponse>, Status> {
        self.coordinator.hello(self.worker).await.map_err(refused)?;
        Ok(Response::new(HelloResponse {
            worker_name: self.worker_name.clone(),
            repository_name: self.repository_name.clone(),
        }))
    }

    async fn next_task(
        &self,
        _: Request<NextTaskRequest>,
    ) -> Result<Response<NextTaskResponse>, Status> {
        let next = self.coordinator.next_task(self.worker).await;
        let answer = match next.map_err(refused)? {
            None => next_task_response::Answer::None(NoTask {}),
            Some(next) if next.is_newly_claimed => {
                next_task_response::Answer::NewlyClaimed(next.task.into())
            }
            Some(next) => next_task_response::Answer::Resumed(next.task.into()),
        };
        Ok(Response::new(NextTaskResponse {
            answer: Some(answer),
        }))
    }

    async fn confirm_start(
        &self,
        request: Request<ConfirmStartRequest>,
    ) -> Result<Response<ConfirmStartResponse>, Status> {
        let task = TaskId(request.into_inner().task_id);
        let confirmed = self.coordinator.confirm_start(self.worker, task).await;
        Ok(Response::new(match unless_lost(confirmed)? {
            Ok(()) => ConfirmStartResponse {
                is_held_by_caller: true,
                no_longer_held: None,
            },
            Err(lost) => ConfirmStartResponse {
                no_longer_held: Some(lost),
                ..Default::default()
            },
        }))
    }

    async fn check_in(
        &self,
        _: Request<CheckInRequest>,
    ) -> Result<Response<CheckInResponse>, Status> {
        let standing = self.coordinator.check_in(self.worker).await;
        let (held, last_held) = match standing.map_err(refused)? {
            Standing::Holds { id, title } => (Some(TaskTitle { id: id.0, title }), None),
            Standing::Lost(lost) => (None, Some(lost.into())),
            Standing::HoldsNothing => (None, None),
        };
        Ok(Response::new(CheckInResponse { held, last_held }))
    }

    async fn wait(&self, request: Request<WaitRequest>) -> Result<Response<WaitResponse>, Status> {
        let wait = NewWait::try_from(request.into_inner());
        let wait = wait.map_err(|error| malformed(&error))?;
        let waited = self.coordinator.wait(self.worker, wait);
        let waited = hold(self.stopped.clone(), waited).await?;
        Ok(Response::new(match unless_lost(waited)? {
            Ok(waited) => waited.into(),
            Err(lost) => WaitResponse {
                no_longer_held: Some(lost),
                ..Default::default()
            },
        }))
    }

    async fn stuck(
        &self,
        request: Request<StuckRequest>,
    ) -> Result<Response<StuckResponse>, Status> {
        let stuck = NewStuckReason::try_from(request.into_inner());
        let stuck = stuck.map_err(|error| malformed(&error))?;
        let said = self.coordinator.say_stuck(self.worker, &stuck).await;
        let no_longer_held = unless_lost(said)?.err();
        Ok(Response::new(StuckResponse {
            is_held_by_caller: no_longer_held.is_none(),
            no_longer_held,
        }))
    }

    async fn resume(
        &self,
        request: Request<ResumeRequest>,
    ) -> Result<Response<ResumeResponse>, Status> {
        let task = TaskId(request.into_inner().task_id);
        let resumed = self.coordinator.resume(self.worker, task).await;
        let no_longer_held = unless_lost(resumed)?.err();
        Ok(Response::new(ResumeResponse {
            is_held_by_caller: no_longer_held.is_none(),
            no_longer_held,
        }))
    }

    async fn list_project_tasks(
        &self,
        _: Request<ListProjectTasksRequest>,
    ) -> Result<Response<ListProjectTasksResponse>, Status> {
        let tasks = self.coordinator.tasks_in_held_project(self.worker);
        let tasks = tasks.await.map_err(refused)?;
        Ok(Response::new(ListProjectTasksResponse {
            tasks: tasks.into_iter().map(Into::into).collect(),
        }))
    }

    async fn get_task(
        &self,
        request: Request<GetTaskRequest>,
    ) -> Result<Response<GetTaskResponse>, Status> {
        let id = TaskId(request.into_inner().task_id);
        let read = self.coordinator.task_in_held_project(self.worker, id);
        Ok(Response::new(match unless_lost(read.await)? {
            Ok((task, is_held_by_caller)) => GetTaskResponse {
                is_held_by_caller,
                task: Some(worker::Task {
                    summary: Some(task.summary.into()),
                    description: task.description,
                }),
                attachments: task.attachments.into_iter().map(Into::into).collect(),
                no_longer_held: None,
            },
            Err(lost) => GetTaskResponse {
                no_longer_held: Some(lost),
                ..Default::default()
            },
        }))
    }

    async fn get_attachment(
        &self,
        request: Request<GetAttachmentRequest>,
    ) -> Result<Response<GetAttachmentResponse>, Status> {
        let id = AttachmentId(request.into_inner().attachment_id);
        let read = self.coordinator.attachment_for_worker(self.worker, id);
        let (attachment, text) = read.await.map_err(refused)?;
        Ok(Response::new(GetAttachmentResponse {
            attachment: Some(attachment.into()),
            text,
        }))
    }

    async fn declare(
        &self,
        request: Request<DeclareRequest>,
    ) -> Result<Response<DeclareResponse>, Status> {
        let declaration = NewDeclaration::try_from(request.into_inner());
        let declaration = declaration.map_err(|error| malformed(&error))?;
        let declared = self.coordinator.declare(self.worker, &declaration).await;
        Ok(Response::new(match unless_lost(declared)? {
            Ok(change) => DeclareResponse {
                is_held_by_caller: true,
                change: Some(change.into()),
                no_longer_held: None,
            },
            Err(lost) => DeclareResponse {
                no_longer_held: Some(lost),
                ..Default::default()
            },
        }))
    }

    async fn plan(&self, request: Request<PlanRequest>) -> Result<Response<PlanResponse>, Status> {
        let made = NewMove::try_from(request.into_inner());
        let made = made.map_err(|error| malformed(&error))?;
        let accepted = self.coordinator.make_move(self.worker, made).await;
        Ok(Response::new(match unless_lost(accepted)? {
            Ok(accepted) => {
                let shown = Shown::from(accepted.progress);
                PlanResponse {
                    is_held_by_caller: true,
                    stage: shown.stage.unwrap_or_default(),
                    accepted_next: shown.accepted_next,
                    stage_change: shown.change,
                    stage_round: shown.round,
                    no_longer_held: None,
                }
            }
            Err(lost) => PlanResponse {
                no_longer_held: Some(lost),
                ..Default::default()
            },
        }))
    }

    async fn implement(
        &self,
        request: Request<ImplementRequest>,
    ) -> Result<Response<ImplementResponse>, Status> {
        let made = NewMove::try_from(request.into_inner());
        let made = made.map_err(|error| malformed(&error))?;
        let implemented = self.coordinator.implement(self.worker, made);
        let implemented = hold(self.stopped.clone(), implemented).await?;
        Ok(Response::new(match unless_lost(implemented)? {
            Ok(implemented) => {
                let watched_paths = implemented.watched_paths.into_iter();
                let watched_paths: Vec<_> = watched_paths
                    .map(|path| worker::WatchedPathMatch {
                        pattern: path.pattern,
                        label: path.label,
                        files: path.files,
                        matches: path.matches,
                    })
                    .collect();
                let shown = Shown::from(Some(implemented.progress));
                ImplementResponse {
                    is_held_by_caller: true,
                    stage: shown.stage.unwrap_or_default(),
                    accepted_next: shown.accepted_next,
                    stage_change: shown.change,
                    stage_round: shown.round,
                    base: implemented.base.to_string(),
                    matches: watched_paths.iter().map(|path| path.matches).sum(),
                    watched_paths,
                    no_longer_held: None,
                }
            }
            Err(lost) => ImplementResponse {
                no_longer_held: Some(lost),
                ..Default::default()
            },
        }))
    }

    async fn checks(
        &self,
        request: Request<ChecksRequest>,
    ) -> Result<Response<ChecksResponse>, Status> {
        let made = NewMove::try_from(request.into_inner());
        let made = made.map_err(|error| malformed(&error))?;
        let accepted = self.coordinator.make_move(self.worker, made).await;
        Ok(Response::new(match unless_lost(accepted)? {
            Ok(accepted) => {
                let shown = Shown::from(accepted.progress);
                ChecksResponse {
                    is_held_by_caller: true,
                    stage: shown.stage.unwrap_or_default(),
                    accepted_next: shown.accepted_next,
                    stage_change: shown.change,
                    stage_round: shown.round,
                    round: accepted.round.unwrap_or_default(),
                    no_longer_held: None,
                }
            }
            Err(lost) => ChecksResponse {
                no_longer_held: Some(lost),
                ..Default::default()
            },
        }))
    }

    async fn self_review(
        &self,
        request: Request<SelfReviewRequest>,
    ) -> Result<Response<SelfReviewResponse>, Status> {
        let made = NewMove::try_from(request.into_inner());
        let made = made.map_err(|error| malformed(&error))?;
        let accepted = self.coordinator.make_move(self.worker, made).await;
        Ok(Response::new(match unless_lost(accepted)? {
            Ok(accepted) => {
                let shown = Shown::from(accepted.progress);
                SelfReviewResponse {
                    is_held_by_caller: true,
                    stage: shown.stage.unwrap_or_default(),
                    accepted_next: shown.accepted_next,
                    stage_change: shown.change,
                    stage_round: shown.round,
                    no_longer_held: None,
                }
            }
            Err(lost) => SelfReviewResponse {
                no_longer_held: Some(lost),
                ..Default::default()
            },
        }))
    }

    async fn verdict(
        &self,
        request: Request<VerdictRequest>,
    ) -> Result<Response<VerdictResponse>, Status> {
        let made = NewMove::try_from(request.into_inner());
        let made = made.map_err(|error| malformed(&error))?;
        let accepted = self.coordinator.make_move(self.worker, made).await;
        Ok(Response::new(match unless_lost(accepted)? {
            Ok(accepted) => {
                let shown = Shown::from(accepted.progress);
                VerdictResponse {
                    is_held_by_caller: true,
                    stage: shown.stage,
                    accepted_next: shown.accepted_next,
                    no_longer_held: None,
                    approval: accepted.approved.map(approval),
                }
            }
            Err(lost) => VerdictResponse {
                no_longer_held: Some(lost),
                ..Default::default()
            },
        }))
    }

    async fn opened(
        &self,
        request: Request<OpenedRequest>,
    ) -> Result<Response<OpenedResponse>, Status> {
        let made = NewMove::try_from(request.into_inner());
        let made = made.map_err(|error| malformed(&error))?;
        let accepted = self.coordinator.make_move(self.worker, made).await;
        Ok(Response::new(OpenedResponse {
            is_held_by_caller: false,
            no_longer_held: unless_lost(accepted)?.err(),
        }))
    }

    async fn report(
        &self,
        request: Request<ReportRequest>,
    ) -> Result<Response<ReportResponse>, Status> {
        let made = NewMove::try_from(request.into_inner());
        let made = made.map_err(|error| malformed(&error))?;
        let accepted = self.coordinator.make_move(self.worker, made);
        let accepted = hold(self.stopped.clone(), accepted).await?;
        Ok(Response::new(ReportResponse {
            is_held_by_caller: false,
            no_longer_held: unless_lost(accepted)?.err(),
        }))
    }
}

#[tonic::async_trait]
#[deny(clippy::missing_trait_methods)]
impl AttachmentService for Caller {
    async fn add_attachment(
        &self,
        request: Request<AddAttachmentRequest>,
    ) -> Result<Response<AddAttachmentResponse>, Status> {
        let most_bytes = self.coordinator.config.attachment_bytes;
        let attachment = NewAttachment::checked(request.into_inner(), most_bytes);
        let attachment = attachment.map_err(|error| malformed(&error))?;
        let (coordinator, worker) = (Arc::clone(&self.coordinator), self.worker);
        let added = async move { coordinator.add_attachment(worker, &attachment).await };
        Ok(Response::new(match unless_lost(to_its_end(added).await)? {
            Ok(id) => AddAttachmentResponse {
                is_held_by_caller: true,
                attachment_id: id.0,
                no_longer_held: None,
            },
            Err(lost) => AddAttachmentResponse {
                no_longer_held: Some(lost),
                ..Default::default()
            },
        }))
    }
}

fn malformed(error: &Malformed) -> Status {
    Refusal::from(error).status()
}

fn unless_lost<T>(
    result: Result<T, WorkerCallError>,
) -> Result<Result<T, worker::LostTask>, Status> {
    match result {
        Ok(answer) => Ok(Ok(answer)),
        Err(WorkerCallError::NoLongerHeld(lost)) => Ok(Err(lost.into())),
        Err(error) => Err(refused(error)),
    }
}

fn refused(error: WorkerCallError) -> Status {
    match error {
        WorkerCallError::NoLongerHeld(_) => RefusalReason::NoTaskHeld.status(),
        WorkerCallError::Refused { refusal, task } => {
            let mut status = refusal.status();
            if let Some(task) = task {
                status.set_source(Arc::new(AboutTask(task)));
            }
            status
        }
        WorkerCallError::Store(error) => {
            let error: Box<dyn Error> = error.into();
            tracing::error!(error, "a Worker's call failed");
            RefusalReason::CoordinatorFailed.status()
        }
    }
}

impl From<Task> for HeldTask {
    fn from(task: Task) -> Self {
        let claim = task.summary.claim.as_ref();
        let shown = Shown::from(claim.map(|claim| claim.progress.clone()));
        Self {
            changes: task.changes.into_iter().map(Into::into).collect(),
            dropped_changes: task.dropped_changes.into_iter().map(Into::into).collect(),
            is_stuck: claim.is_some_and(|claim| claim.is_stuck),
            approval: claim.and_then(|claim| claim.approved.clone()).map(approval),
            was_approval_dropped: claim.is_some_and(|claim| claim.was_approval_dropped),
            sent_back: claim
                .and_then(|claim| claim.sent_back)
                .map(|sent_back| worker::SentBack {
                    feedback_attachment_id: sent_back.feedback.0,
                    is_taken_up: sent_back.is_taken_up,
                }),
            stage: shown.stage,
            accepted_next: shown.accepted_next,
            stage_change: shown.change,
            stage_round: shown.round,
            task: Some(worker::Task {
                summary: Some(task.summary.into()),
                description: task.description,
            }),
            dependencies: task.dependencies.into_iter().map(Into::into).collect(),
        }
    }
}

impl From<DroppedTaskChange> for worker::DroppedChange {
    fn from(change: DroppedTaskChange) -> Self {
        Self {
            key: change.key,
            values: Some(change.values.into()),
            is_watched: !change.watched_paths.is_empty(),
        }
    }
}

impl From<TaskChange> for worker::Change {
    fn from(change: TaskChange) -> Self {
        let implemented = change.implemented;
        let is_due_again = implemented.as_ref().is_some_and(|it| it.is_due_again);
        let (base, head) = implemented.map(|it| (it.base, it.head)).unzip();
        Self {
            key: change.key,
            values: Some(change.values.into()),
            base,
            head,
            is_due_again,
            stage: change.stage.map(|stage| worker::Stage::from(stage).into()),
            checks: change.checks.map(|checks| worker::LatestChecks {
                result: worker::ChecksResult::from(checks.result).into(),
                round: checks.round,
                is_current: checks.is_current,
            }),
            reviews: change
                .reviews
                .into_iter()
                .map(|review| worker::LatestReview {
                    reviewer: worker::Reviewer::from(review.reviewer).into(),
                    result: worker::ReviewResult::from(review.result).into(),
                    round: review.round,
                    is_current: review.is_current,
                })
                .collect(),
            required_reviews: change
                .required_reviews
                .into_iter()
                .map(|reviewer| worker::Reviewer::from(reviewer).into())
                .collect(),
        }
    }
}

impl From<Waited> for WaitResponse {
    fn from(waited: Waited) -> Self {
        let (end, attachment, approved) = match waited {
            Waited::NothingYet => (WaitEnd::NothingYet, None, None),
            Waited::NotWaiting => (WaitEnd::NotWaiting, None, None),
            Waited::AttachmentAdded(id) => (WaitEnd::AttachmentAdded, Some(id), None),
            Waited::SentBack(feedback) => (WaitEnd::SentBack, Some(feedback), None),
            Waited::Approved(approved) => (WaitEnd::Approved, None, Some(approved)),
        };
        Self {
            is_held_by_caller: true,
            end: end.into(),
            no_longer_held: None,
            attachment_id: attachment.map(|id| id.0),
            approval: approved.map(approval),
        }
    }
}

fn approval(approved: Approved) -> worker::Approval {
    let commits = approved
        .commits
        .into_iter()
        .map(|covered| worker::ApprovedCommit {
            change: covered.change.to_string(),
            commit: covered.commit.to_string(),
        });
    worker::Approval {
        commits: commits.collect(),
        unread_attachment_ids: approved.unread.into_iter().map(|id| id.0).collect(),
    }
}

impl From<LostTask> for worker::LostTask {
    fn from(lost: LostTask) -> Self {
        let end = match lost.end {
            ClaimEnd::Cancelled => worker::ClaimEnd::Cancelled,
            ClaimEnd::Released => worker::ClaimEnd::Released,
            ClaimEnd::Rejected => worker::ClaimEnd::Rejected,
        };
        Self {
            id: lost.id.0,
            title: lost.title,
            end: end.into(),
        }
    }
}

#[derive(Default)]
struct Shown {
    stage: Option<i32>,
    accepted_next: Vec<i32>,
    change: Option<String>,
    round: Option<u32>,
}

impl From<Option<Progress>> for Shown {
    fn from(progress: Option<Progress>) -> Self {
        let Some(progress) = progress else {
            return Self::default();
        };
        let accepted_next = progress.accepted_next.into_iter();
        Self {
            stage: progress
                .stage
                .map(|stage| worker::Stage::from(stage).into()),
            accepted_next: accepted_next
                .map(|accepted| worker::Move::from(accepted).into())
                .collect(),
            change: progress.change.map(|key| key.to_string()),
            round: progress.round,
        }
    }
}

impl From<Dependency> for worker::Dependency {
    fn from(dependency: Dependency) -> Self {
        let (attachment, commit, branch) = match dependency.report {
            None => (None, None, None),
            Some(report) => (Some(report.attachment), report.commit, report.branch),
        };
        Self {
            task: Some(dependency.task.into()),
            report: attachment.map(Into::into),
            report_commit: commit,
            report_branch: branch,
        }
    }
}

impl From<Attachment> for worker::Attachment {
    fn from(attachment: Attachment) -> Self {
        Self {
            id: attachment.id.0,
            task_id: attachment.task.0,
            label: worker::AttachmentLabel::from(attachment.label).into(),
            worker: attachment.worker,
            change: attachment.change,
        }
    }
}

impl From<TaskSummary> for worker::TaskSummary {
    fn from(task: TaskSummary) -> Self {
        Self {
            id: task.id.0,
            kind: worker::TaskKind::from(task.kind).into(),
            repository: task.repository,
            title: task.title,
            ticket: task.ticket,
            is_part_of_ticket: task.is_part_of_ticket,
            minimum_risk: task
                .minimum_risk
                .map(|level| worker::RiskLevel::from(level).into()),
            priority: worker::Priority::from(task.priority).into(),
            depends_on: task.depends_on.into_iter().map(|id| id.0).collect(),
            state: worker::TaskState::from(task.state).into(),
            holder: task.claim.map(|claim| claim.worker),
            pull_requests: task.pull_requests.into_iter().map(Into::into).collect(),
            is_rejected: task.is_rejected,
        }
    }
}

impl From<OpenedPullRequest> for worker::PullRequest {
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

#[derive(Clone)]
pub struct WorkerServices {
    calls: WorkerServiceServer<Caller>,
    uploads: AttachmentServiceServer<Caller>,
    exports: LogsServiceServer<UsageDoor>,
}

impl Service<http::Request<Body>> for WorkerServices {
    type Response = http::Response<Body>;
    type Error = Infallible;
    type Future = BoxFuture<Self::Response, Infallible>;

    fn poll_ready(&mut self, _: &mut Context<'_>) -> Poll<Result<(), Infallible>> {
        Poll::Ready(Ok(()))
    }

    fn call(&mut self, request: http::Request<Body>) -> Self::Future {
        let service = request.uri().path().split('/').nth(1);
        if service == Some(AttachmentServiceServer::<Caller>::NAME) {
            self.uploads.call(request)
        } else if service == Some(LogsServiceServer::<UsageDoor>::NAME) {
            self.exports.call(request)
        } else {
            self.calls.call(request)
        }
    }
}

pub fn worker_service(
    coordinator: Arc<Coordinator>,
    port: &WorkerPort,
    stopped: watch::Receiver<()>,
) -> Recorded<Gate<WorkerServices, impl Check + use<>>> {
    let recorder = Recorder::new(Arc::clone(&coordinator), port.worker);
    let calls_per_minute = coordinator.config.worker_calls_per_minute;
    let rate = CallRate::new(calls_per_minute, coordinator.clock.clone());
    let longest_upload = coordinator
        .config
        .attachment_bytes
        .saturating_add(UPLOAD_BESIDES_THE_TEXT);
    let clock = coordinator.clock.clone();
    let rate_of_exports = CallRate::of(EXPORTS_AT_ONCE, BETWEEN_EXPORTS, clock);
    let door = UsageDoor::new(Arc::clone(&coordinator), port);
    let caller = Arc::new(Caller {
        coordinator,
        worker: port.worker,
        worker_name: port.worker_name.clone(),
        repository_name: port.repository_name.clone(),
        stopped,
    });
    let services = WorkerServices {
        calls: WorkerServiceServer::from_arc(Arc::clone(&caller))
            .max_decoding_message_size(LONGEST_MESSAGE),
        uploads: AttachmentServiceServer::from_arc(caller)
            .max_decoding_message_size(usize::try_from(longest_upload).unwrap_or(usize::MAX)),
        exports: LogsServiceServer::new(door).max_decoding_message_size(LONGEST_EXPORT),
    };
    let check = worker_check(port.token_hash.clone(), rate, rate_of_exports);
    Recorded::new(Gate::new(services, check), recorder)
}

#[cfg(test)]
mod tests {
    use std::future::poll_fn;
    use std::pin::Pin;

    use brig_domain::RefusalRowKind;
    use brig_proto::RefusalKind;
    use brig_proto::host::host_service_client::HostServiceClient;
    use brig_proto::host::{
        self, AddTasksRequest, CancelTaskRequest, GetStatusResponse, ReleaseTaskRequest,
    };
    use brig_proto::worker::attachment_service_client::AttachmentServiceClient;
    use brig_proto::worker::next_task_response::Answer;
    use brig_proto::worker::worker_service_client::WorkerServiceClient;
    use brig_proto::{
        EXPORT_PATH, PROTOCOL_VERSION, PROTOCOL_VERSION_HEADER, send_protocol_version,
    };
    use http_body::{Body as HttpBody, Frame};
    use jiff::Timestamp;
    use tonic::Code;
    use tonic::client::Grpc;
    use tonic::codegen::http::uri::PathAndQuery;
    use tonic::codegen::{Bytes, Context, Poll};
    use tonic::metadata::{MetadataMap, MetadataValue};
    use tonic::service::Interceptor;
    use tonic::service::interceptor::InterceptedService;
    use tonic::transport::{Channel, Endpoint};
    use tonic_prost::ProstCodec;

    use super::*;
    use crate::server::tests::{Served, new_worker, register_repository};
    use crate::{Clock, Config, Door, Registration, Update};

    const HELLO: &str = "/brig.worker.v1.WorkerService/Hello";
    const NO_SUCH_METHOD: &str = "/brig.worker.v1.WorkerService/Goodbye";
    const NO_SUCH_SERVICE: &str = "/nowhere";
    const GET_STATUS: &str = "/brig.host.v1.HostService/GetStatus";
    const CANCEL_TASK: &str = "/brig.host.v1.HostService/CancelTask";
    const MARK_REFUSALS_SEEN: &str = "/brig.worker.v1.WorkerService/MarkRefusalsSeen";
    const RELEASE_TASK: &str = "/brig.host.v1.HostService/ReleaseTask";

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
        let mut with_a_repository = new_worker("ada");
        with_a_repository.repository = Some(register_repository(coordinator, "brig").await);
        let ada = coordinator
            .register_worker(with_a_repository, Door::Socket)
            .await
            .unwrap();
        let grace = coordinator
            .register_worker(new_worker("grace"), Door::Socket)
            .await
            .unwrap();
        let pending = hello(&ada).await;
        assert_eq!(pending.worker_name, "ada");
        assert_eq!(pending.repository_name.as_deref(), Some("brig"));
        coordinator
            .confirm_worker(&"ada".parse().unwrap(), Door::Socket)
            .await
            .unwrap();
        assert_eq!(hello(&ada).await, pending);
        assert_eq!(hello(&grace).await.worker_name, "grace");
        assert_eq!(hello(&grace).await.repository_name, None);
    }

    #[tokio::test]
    async fn without_the_ports_own_token_every_path_gets_the_same_answer() {
        let served = Served::new(Clock::system()).await;
        let coordinator = &served.coordinator;
        let ada = coordinator
            .register_worker(new_worker("ada"), Door::Socket)
            .await
            .unwrap();
        let grace = coordinator
            .register_worker(new_worker("grace"), Door::Socket)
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
            .register_worker(new_worker("ada"), Door::Socket)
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
            for path in [
                NO_SUCH_METHOD,
                NO_SUCH_SERVICE,
                GET_STATUS,
                MARK_REFUSALS_SEEN,
            ] {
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
            .register_worker(new_worker("ada"), Door::Socket)
            .await
            .unwrap();
        let channel = channel(ada.port).await;
        for path in [GET_STATUS, CANCEL_TASK, RELEASE_TASK] {
            let headers = headers(&[bearer(&ada)], Some(PROTOCOL_VERSION));
            let refusal = call::<GetStatusResponse>(&channel, path, headers).await;
            assert_eq!(refusal.unwrap_err().code(), Code::Unimplemented, "{path}");
        }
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

    fn kind_and_reason(status: &Status) -> (RefusalKind, Option<RefusalReason>) {
        let reason = Refusal::from_status(status).map(|refusal| refusal.reason());
        assert_eq!(status.details().is_empty(), reason.is_none());
        (RefusalKind::without_detail(status.code()), reason)
    }

    #[tokio::test]
    async fn the_first_check_that_fails_answers() {
        let served = Served::new(Clock::system()).await;
        let ada = served
            .coordinator
            .register_worker(new_worker("ada"), Door::Socket)
            .await;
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
        assert_eq!(
            kind_and_reason(&sent.clone().answer(ada.port).await),
            identity
        );

        sent.authorization = bearer(&ada);
        let unknown_call = (RefusalKind::UnknownCall, None);
        assert_eq!(
            kind_and_reason(&sent.clone().answer(ada.port).await),
            unknown_call
        );

        sent.path = HELLO;
        let version = (RefusalKind::Version, Some(RefusalReason::Version));
        assert_eq!(
            kind_and_reason(&sent.clone().answer(ada.port).await),
            version
        );

        sent.version = PROTOCOL_VERSION;
        let not_grpc = (RefusalKind::Malformed, Some(RefusalReason::NotGrpc));
        assert_eq!(
            kind_and_reason(&sent.clone().answer(ada.port).await),
            not_grpc
        );
        sent.method = "POST";
        assert_eq!(
            kind_and_reason(&sent.clone().answer(ada.port).await),
            not_grpc
        );

        sent.content_type = "application/grpc";
        let size = (RefusalKind::Size, None);
        assert_eq!(kind_and_reason(&sent.clone().answer(ada.port).await), size);

        sent.body = framed(&"\x07".repeat(MESSAGE_CAP));
        let not_protobuf = (RefusalKind::Malformed, Some(RefusalReason::NotProtobuf));
        assert_eq!(
            kind_and_reason(&sent.clone().answer(ada.port).await),
            not_protobuf
        );

        let unknown_field = "\x78\x01";
        sent.body = framed(unknown_field);
        let not_canonical = (RefusalKind::Malformed, Some(RefusalReason::NotCanonical));
        assert_eq!(kind_and_reason(&sent.answer(ada.port).await), not_canonical);
    }

    #[tokio::test]
    async fn only_a_grpc_call_with_one_whole_uncompressed_message_is_taken() {
        let served = Served::new(Clock::system()).await;
        let ada = served
            .coordinator
            .register_worker(new_worker("ada"), Door::Socket)
            .await;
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
            assert_eq!(kind_and_reason(&answer), not_grpc, "{content_type}");
        }
        for method in ["GET", "PUT", "OPTIONS"] {
            let mut sent = Sent::hello(&ada);
            sent.method = method;
            assert_eq!(
                kind_and_reason(&sent.answer(ada.port).await),
                not_grpc,
                "{method}"
            );
        }
        let mut compressed = Sent::hello(&ada);
        compressed.encoding = Some("gzip");
        let unknown_call = (RefusalKind::UnknownCall, None);
        assert_eq!(
            kind_and_reason(&compressed.answer(ada.port).await),
            unknown_call
        );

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
            assert_eq!(kind_and_reason(&answer), not_one_message, "{body:?}");
        }
    }

    async fn client(
        registration: &Registration,
    ) -> WorkerServiceClient<InterceptedService<Channel, impl Interceptor + use<>>> {
        let authorization: MetadataValue<_> = bearer(registration).parse().unwrap();
        let channel = channel(registration.port).await;
        WorkerServiceClient::with_interceptor(channel, move |mut request: Request<()>| {
            let metadata = request.metadata_mut();
            metadata.insert("authorization", authorization.clone());
            send_protocol_version(request)
        })
    }

    async fn coordinator_with_tasks(served: &Served) -> Registration {
        let coordinator = &served.coordinator;
        for name in ["web", "api"] {
            let name = name.parse().unwrap();
            let created = coordinator.create_project(&name, Door::Socket);
            created.await.unwrap();
        }
        let new_task = |project: &str, title: &str, depends_on: &[i64]| host::NewTask {
            project: project.into(),
            kind: host::TaskKind::Report.into(),
            title: title.into(),
            description: Some(format!("{title}?")),
            depends_on: depends_on.into(),
            ..Default::default()
        };
        for task in [
            new_task("web", "One", &[]),
            new_task("api", "Secret", &[]),
            new_task("web", "Two", &[1]),
        ] {
            let tasks = AddTasksRequest { tasks: vec![task] }.try_into().unwrap();
            coordinator.add_tasks(&tasks, Door::Socket).await.unwrap();
        }
        let registration = coordinator
            .register_worker(new_worker("ada"), Door::Socket)
            .await
            .unwrap();
        coordinator
            .confirm_worker(&"ada".parse().unwrap(), Door::Socket)
            .await
            .unwrap();
        registration
    }

    fn stuck(task_id: i64, reason: &str) -> StuckRequest {
        let reason = reason.into();
        StuckRequest { task_id, reason }
    }

    fn told(refused: &Status) -> (Code, RefusalReason) {
        let detail = Refusal::from_status(refused).unwrap();
        assert_eq!(refused.message(), detail.to_string());
        (refused.code(), detail.reason())
    }

    fn summary(id: i64, title: &str) -> worker::TaskSummary {
        worker::TaskSummary {
            id,
            kind: worker::TaskKind::Report.into(),
            title: title.into(),
            priority: worker::Priority::Normal.into(),
            state: worker::TaskState::Ready.into(),
            ..Default::default()
        }
    }

    #[tokio::test]
    async fn without_a_task_only_three_calls_are_answered() {
        let served = Served::new(Clock::system()).await;
        let ada = coordinator_with_tasks(&served).await;
        let mut client = client(&ada).await;
        client.hello(HelloRequest {}).await.unwrap();
        let held = client.check_in(CheckInRequest {}).await.unwrap();
        assert_eq!(held.into_inner(), CheckInResponse::default());
        let confirmed = client.confirm_start(ConfirmStartRequest { task_id: 1 });
        let confirmed = confirmed.await.unwrap_err();
        let listed = client.list_project_tasks(ListProjectTasksRequest {});
        let listed = listed.await.unwrap_err();
        let read = client.get_task(GetTaskRequest { task_id: 1 }).await;
        for refused in [confirmed, listed, read.unwrap_err()] {
            let expected = (Code::FailedPrecondition, RefusalReason::NoTaskHeld);
            assert_eq!(told(&refused), expected);
        }
        client.next_task(NextTaskRequest {}).await.unwrap();
    }

    #[tokio::test]
    async fn a_claimed_task_comes_with_what_it_depends_on_and_what_is_accepted_next() {
        let served = Served::new(Clock::system()).await;
        let ada = coordinator_with_tasks(&served).await;
        sqlx::query("UPDATE tasks SET completed_at_ms = 1 WHERE id <> 3")
            .execute(served.coordinator.store.pool())
            .await
            .unwrap();
        let mut client = client(&ada).await;
        let held = HeldTask {
            task: Some(worker::Task {
                summary: Some(worker::TaskSummary {
                    depends_on: vec![1],
                    state: worker::TaskState::Claimed.into(),
                    holder: Some("ada".into()),
                    ..summary(3, "Two")
                }),
                description: Some("Two?".into()),
            }),
            dependencies: vec![worker::Dependency {
                task: Some(worker::TaskSummary {
                    state: worker::TaskState::Complete.into(),
                    ..summary(1, "One")
                }),
                report: None,
                report_commit: None,
                report_branch: None,
            }],
            stage: Some(worker::Stage::Plan.into()),
            accepted_next: vec![worker::Move::Plan.into()],
            is_stuck: false,
            changes: vec![],
            stage_change: None,
            dropped_changes: vec![],
            stage_round: None,
            sent_back: None,
            approval: None,
            was_approval_dropped: false,
        };
        let next = client.next_task(NextTaskRequest {}).await.unwrap();
        let newly_claimed = Answer::NewlyClaimed(held.clone());
        assert_eq!(next.into_inner().answer, Some(newly_claimed));
        for _ in 0..2 {
            let confirmed = client.confirm_start(ConfirmStartRequest { task_id: 3 });
            assert!(confirmed.await.unwrap().into_inner().is_held_by_caller);
        }
        let next = client.next_task(NextTaskRequest {}).await.unwrap();
        assert_eq!(
            next.into_inner().answer,
            Some(Answer::Resumed(held.clone()))
        );
        client.stuck(stuck(3, "What for?")).await.unwrap();
        let next = client.next_task(NextTaskRequest {}).await.unwrap();
        let is_stuck = true;
        let expected = Answer::Resumed(HeldTask { is_stuck, ..held });
        assert_eq!(next.into_inner().answer, Some(expected));
        let held = client.check_in(CheckInRequest {}).await.unwrap();
        let title = "Two".into();
        assert_eq!(held.into_inner().held, Some(TaskTitle { id: 3, title }));
    }

    #[tokio::test]
    async fn a_worker_is_told_the_repository_of_its_task() {
        let served = Served::new(Clock::system()).await;
        let coordinator = &served.coordinator;
        coordinator_with_tasks(&served).await;
        let mut grace = new_worker("grace");
        grace.repository = Some(register_repository(coordinator, "brig").await);
        let grace = coordinator.register_worker(grace, Door::Socket).await;
        let grace = grace.unwrap();
        let confirmed = coordinator.confirm_worker(&grace.name, Door::Socket);
        confirmed.await.unwrap();
        let task = host::NewTask {
            project: "web".into(),
            kind: host::TaskKind::PullRequest.into(),
            repository: Some("brig".into()),
            title: "Build".into(),
            description: Some("Build?".into()),
            priority: Some(host::Priority::High.into()),
            ..Default::default()
        };
        let tasks = AddTasksRequest { tasks: vec![task] }.try_into().unwrap();
        coordinator.add_tasks(&tasks, Door::Socket).await.unwrap();

        let mut client = client(&grace).await;
        let build = worker::TaskSummary {
            kind: worker::TaskKind::PullRequest.into(),
            repository: Some("brig".into()),
            priority: worker::Priority::High.into(),
            state: worker::TaskState::Claimed.into(),
            holder: Some("grace".into()),
            ..summary(4, "Build")
        };
        let held = HeldTask {
            task: Some(worker::Task {
                summary: Some(build.clone()),
                description: Some("Build?".into()),
            }),
            stage: Some(worker::Stage::Plan.into()),
            accepted_next: vec![worker::Move::Plan.into()],
            ..Default::default()
        };
        let next = client.next_task(NextTaskRequest {}).await.unwrap();
        assert_eq!(next.into_inner().answer, Some(Answer::NewlyClaimed(held)));
        let listed = client.list_project_tasks(ListProjectTasksRequest {}).await;
        let listed = listed.unwrap().into_inner().tasks;
        let repositories = listed.iter().map(|task| task.repository.as_deref());
        assert_eq!(repositories.collect::<Vec<_>>(), [None, None, Some("brig")]);
        assert_eq!(listed.last(), Some(&build));
    }

    fn planned(key: &str) -> worker::PlannedChange {
        worker::PlannedChange {
            key: key.into(),
            values: Some(worker::ChangeValues {
                risk_level: worker::RiskLevel::Low.into(),
                custom_sensitive_areas: vec!["tax-rules".into()],
                judgement_calls: vec![worker::JudgementCall {
                    kind: worker::JudgementCallKind::Product.into(),
                    chosen: "Round up".into(),
                    rejected: "Round down".into(),
                }],
                ..Default::default()
            }),
        }
    }

    fn up_to(last: worker::Reviewer) -> Vec<i32> {
        (worker::Reviewer::Code.into()..=last.into()).collect()
    }

    #[tokio::test]
    async fn a_worker_and_the_host_side_are_told_the_changes_of_a_task() {
        let served = Served::new(Clock::system()).await;
        let coordinator = &served.coordinator;
        let ada = coordinator_with_tasks(&served).await;
        let mut client = client(&ada).await;
        client.next_task(NextTaskRequest {}).await.unwrap();
        let task_id = 1;
        let started = ConfirmStartRequest { task_id };
        client.confirm_start(started).await.unwrap();
        register_repository(coordinator, "brig").await;
        sqlx::query("UPDATE tasks SET kind = 'pull-request', repository_id = 1 WHERE id = 1")
            .execute(coordinator.store.pool())
            .await
            .unwrap();
        let mut uploads = uploads(&ada).await;
        let plan = document(task_id, worker::AttachmentLabel::Plan, "- How");
        uploads.add_attachment(plan).await.unwrap();
        let plan = PlanRequest {
            task_id,
            plan_attachment_id: 1,
            changes: vec![planned("schema"), planned("api")],
        };
        let expected = PlanResponse {
            is_held_by_caller: true,
            stage: worker::Stage::Implement.into(),
            accepted_next: vec![worker::Move::Implement.into(), worker::Move::Plan.into()],
            stage_change: Some("schema".into()),
            ..Default::default()
        };
        for _ in 0..2 {
            let accepted = client.plan(plan.clone()).await.unwrap();
            assert_eq!(accepted.into_inner(), expected);
        }
        let declaration = DeclareRequest {
            task_id,
            change: "api".into(),
            risk_level: Some(worker::RiskLevel::High.into()),
            sensitive_areas: vec![worker::SensitiveArea::Money.into()],
            touches_interface: true,
            ..Default::default()
        };
        let [schema, api] = ["schema", "api"].map(|key| worker::Change {
            key: key.into(),
            values: planned(key).values,
            stage: Some(worker::Stage::Implement.into()),
            required_reviews: up_to(worker::Reviewer::Security),
            ..Default::default()
        });
        let api = worker::Change {
            required_reviews: up_to(worker::Reviewer::Interface),
            values: api.values.map(|values| worker::ChangeValues {
                risk_level: worker::RiskLevel::High.into(),
                sensitive_areas: vec![worker::SensitiveArea::Money.into()],
                touches_interface: true,
                ..values
            }),
            ..api
        };
        let expected = DeclareResponse {
            is_held_by_caller: true,
            change: Some(api.clone()),
            no_longer_held: None,
        };
        for _ in 0..2 {
            let declared = client.declare(declaration.clone()).await.unwrap();
            assert_eq!(declared.into_inner(), expected);
        }
        let more = AddAttachmentRequest {
            change: Some("api".into()),
            ..document(task_id, worker::AttachmentLabel::FollowUp, "- More")
        };
        uploads.add_attachment(more).await.unwrap();
        let read = client.get_task(GetTaskRequest { task_id }).await.unwrap();
        let attachments = read.into_inner().attachments;
        let about: Vec<_> = attachments.iter().map(worker::Attachment::change).collect();
        assert_eq!(about, ["", "api"]);

        let next = client.next_task(NextTaskRequest {}).await.unwrap();
        let Some(Answer::Resumed(held)) = next.into_inner().answer else {
            panic!("the Task is not resumed");
        };
        assert_eq!(held.stage(), worker::Stage::Implement);
        assert_eq!(held.stage_change(), "schema");
        assert_eq!(held.changes, [schema, api]);

        let task = coordinator.task(TaskId(task_id)).await.unwrap();
        let shown = host::GetTaskResponse::from(task);
        assert_eq!(shown.risk_level(), host::RiskLevel::High);
        let claim = shown.summary.unwrap().claim.unwrap();
        assert_eq!(claim.stage_change(), "schema");
        let keys: Vec<_> = shown.changes.iter().map(|change| &*change.key).collect();
        assert_eq!(keys, ["schema", "api"]);
        let api = shown.changes[1].values.as_ref().unwrap();
        assert_eq!(api.custom_sensitive_areas, ["tax-rules"]);
        assert_eq!(api.judgement_calls[0].rejected, "Round down");
        assert_eq!(shown.changes[1].worker, "ada");
        assert_eq!(shown.attachments[1].change(), "api");

        let declaration = DeclareRequest {
            risk_level: Some(worker::RiskLevel::Low.into()),
            ..declaration
        };
        let refused = told(&client.declare(declaration).await.unwrap_err());
        assert_eq!(refused.1, RefusalReason::RiskLowered);
    }

    #[tokio::test]
    async fn a_worker_reads_its_own_project_and_no_other() {
        let served = Served::new(Clock::system()).await;
        let ada = coordinator_with_tasks(&served).await;
        let mut client = client(&ada).await;
        client.next_task(NextTaskRequest {}).await.unwrap();
        let one = worker::TaskSummary {
            state: worker::TaskState::Claimed.into(),
            holder: Some("ada".into()),
            ..summary(1, "One")
        };
        let two = worker::TaskSummary {
            depends_on: vec![1],
            state: worker::TaskState::Blocked.into(),
            ..summary(3, "Two")
        };
        let listed = client.list_project_tasks(ListProjectTasksRequest {}).await;
        assert_eq!(
            listed.unwrap().into_inner().tasks,
            [one.clone(), two.clone()]
        );
        for (task_id, summary, is_held_by_caller) in [(1, one, true), (3, two, false)] {
            let read = client.get_task(GetTaskRequest { task_id }).await.unwrap();
            let description = Some(format!("{}?", summary.title));
            let expected = GetTaskResponse {
                is_held_by_caller,
                task: Some(worker::Task {
                    summary: Some(summary),
                    description,
                }),
                attachments: vec![],
                no_longer_held: None,
            };
            assert_eq!(read.into_inner(), expected);
        }

        let mut answers = Vec::new();
        for task_id in [2, 99, 0, -1] {
            let read = client.get_task(GetTaskRequest { task_id }).await;
            answers.push(read.unwrap_err());
            let confirmed = client.confirm_start(ConfirmStartRequest { task_id }).await;
            answers.push(confirmed.unwrap_err());
        }
        for refused in answers {
            let expected = (Code::PermissionDenied, RefusalReason::NotAllowed);
            assert_eq!(told(&refused), expected);
        }
    }

    async fn uploads(
        registration: &Registration,
    ) -> AttachmentServiceClient<InterceptedService<Channel, impl Interceptor + use<>>> {
        let authorization: MetadataValue<_> = bearer(registration).parse().unwrap();
        let channel = channel(registration.port).await;
        AttachmentServiceClient::with_interceptor(channel, move |mut request: Request<()>| {
            let metadata = request.metadata_mut();
            metadata.insert("authorization", authorization.clone());
            send_protocol_version(request)
        })
    }

    #[tokio::test]
    async fn the_board_hears_of_an_attachment_whose_worker_stopped_waiting() {
        let served = Served::new(Clock::system()).await;
        let ada = coordinator_with_tasks(&served).await;
        let next = client(&ada).await.next_task(NextTaskRequest {}).await;
        next.unwrap();
        let coordinator = Arc::clone(&served.coordinator);
        let mut workers = coordinator.store.workers().await.unwrap();
        let ada = workers.remove(0);
        let caller = Caller {
            coordinator,
            worker: ada.id,
            worker_name: ada.name,
            repository_name: None,
            stopped: watch::channel(()).1,
        };
        let mut updates = served.coordinator.updates();
        let plan = document(1, worker::AttachmentLabel::Plan, "- How");
        let mut call = caller.add_attachment(Request::new(plan));
        let answered = poll_fn(|context| Poll::Ready(call.as_mut().poll(context))).await;
        assert!(answered.is_pending());
        drop(call);
        while updates.next().await != Some(Update::Task(TaskId(1))) {}
        let task = served.coordinator.task(TaskId(1)).await.unwrap();
        assert_eq!(task.attachments.len(), 1);
    }

    fn document(task_id: i64, label: worker::AttachmentLabel, text: &str) -> AddAttachmentRequest {
        AddAttachmentRequest {
            task_id,
            label: label.into(),
            text: text.into(),
            change: None,
        }
    }

    #[tokio::test]
    async fn an_upload_has_a_size_cap_of_its_own_and_a_text_over_its_cap_is_not_cut() {
        const TEXT_CAP: usize = 100_000;
        let config = Config {
            attachment_bytes: 100_000,
            ..Config::default()
        };
        let served = Served::configured(Clock::system(), config).await;
        let ada = coordinator_with_tasks(&served).await;
        client(&ada)
            .await
            .next_task(NextTaskRequest {})
            .await
            .unwrap();
        let mut uploads = uploads(&ada).await;
        let of_length = |length| document(1, worker::AttachmentLabel::Plan, &"x".repeat(length));
        let added = uploads.add_attachment(of_length(TEXT_CAP)).await.unwrap();
        let added = added.into_inner();
        assert!(added.is_held_by_caller);
        let read = GetAttachmentRequest {
            attachment_id: added.attachment_id,
        };
        let read = client(&ada).await.get_attachment(read).await.unwrap();
        assert_eq!(read.into_inner().text.len(), TEXT_CAP);

        for length in [TEXT_CAP + 1, TEXT_CAP + 16_000] {
            let refused = uploads.add_attachment(of_length(length)).await;
            let refused = refused.unwrap_err();
            let expected = (Code::InvalidArgument, RefusalReason::TextTooLong);
            assert_eq!(told(&refused), expected);
            let detail = Refusal::from_status(&refused).unwrap();
            assert_eq!(detail.field.as_deref(), Some("text"));
        }
        let refused = uploads.add_attachment(of_length(TEXT_CAP + 16_384)).await;
        let refused = refused.unwrap_err();
        assert_eq!(kind_and_reason(&refused), (RefusalKind::Size, None));
        let task = served.coordinator.task(TaskId(1)).await.unwrap();
        assert_eq!(task.attachments.len(), 1);
    }

    #[tokio::test]
    async fn an_upload_goes_through_the_same_gate_as_every_other_call() {
        const UPLOAD: &str = "/brig.worker.v1.AttachmentService/AddAttachment";
        let served = Served::new(Clock::system()).await;
        let ada = coordinator_with_tasks(&served).await;
        let mut sent = Sent::hello(&ada);
        sent.path = UPLOAD;
        sent.version = PROTOCOL_VERSION + 1;
        let version = (RefusalKind::Version, Some(RefusalReason::Version));
        assert_eq!(
            kind_and_reason(&sent.clone().answer(ada.port).await),
            version
        );
        sent.authorization = "Bearer guess".into();
        let identity = (RefusalKind::Identity, None);
        assert_eq!(kind_and_reason(&sent.answer(ada.port).await), identity);
        for path in [
            "/brig.worker.v1.AttachmentService/Goodbye",
            "/brig.worker.v1.AttachmentService",
            "/brig.worker.v1.WorkerService/AddAttachment",
        ] {
            let mut sent = Sent::hello(&ada);
            sent.path = path;
            let unknown_call = (RefusalKind::UnknownCall, None);
            let answer = sent.answer(ada.port).await;
            assert_eq!(kind_and_reason(&answer), unknown_call, "{path}");
        }
    }

    #[tokio::test]
    async fn the_moves_of_a_report_task_are_answered_over_the_port() {
        use worker::AttachmentLabel::{Plan, Report};
        let config = Config {
            attachments_per_claim: 2,
            ..Config::default()
        };
        let served = Served::configured(Clock::system(), config).await;
        let ada = coordinator_with_tasks(&served).await;
        let mut client = client(&ada).await;
        let mut uploads = uploads(&ada).await;
        client.next_task(NextTaskRequest {}).await.unwrap();
        let confirmed = client.confirm_start(ConfirmStartRequest { task_id: 1 });
        confirmed.await.unwrap();
        for (label, text) in [(Plan, "- How"), (Report, "- What")] {
            let added = uploads.add_attachment(document(1, label, text)).await;
            added.unwrap();
        }
        let refused = uploads.add_attachment(document(1, Plan, "- More")).await;
        let expected = (Code::ResourceExhausted, RefusalReason::TooManyAttachments);
        assert_eq!(told(&refused.unwrap_err()), expected);
        let refused = uploads.add_attachment(document(1, Plan, "\u{1b}[2J")).await;
        let expected = (Code::InvalidArgument, RefusalReason::ControlCharacter);
        assert_eq!(told(&refused.unwrap_err()), expected);

        let guidance = document(1, worker::AttachmentLabel::Guidance, "- Do");
        let refused = uploads.add_attachment(guidance).await;
        let expected = (Code::InvalidArgument, RefusalReason::Field);
        assert_eq!(told(&refused.unwrap_err()), expected);

        let mut report = ReportRequest {
            task_id: 1,
            report_attachment_id: 2,
            commit: None,
            branch: None,
        };
        let refused = client.report(report.clone()).await.unwrap_err();
        let expected = (Code::FailedPrecondition, RefusalReason::MoveOutOfOrder);
        assert_eq!(told(&refused), expected);
        let detail = Refusal::from_status(&refused).unwrap();
        let accepted_next: Vec<_> = detail.accepted_next().collect();
        assert_eq!(accepted_next, [worker::Move::Plan]);

        for _ in 0..2 {
            let plan = PlanRequest {
                task_id: 1,
                plan_attachment_id: 1,
                changes: vec![],
            };
            let expected = PlanResponse {
                is_held_by_caller: true,
                stage: worker::Stage::Investigate.into(),
                accepted_next: vec![worker::Move::Report.into()],
                stage_change: None,
                stage_round: None,
                no_longer_held: None,
            };
            let accepted = client.plan(plan).await.unwrap();
            assert_eq!(accepted.into_inner(), expected);
        }

        report.commit = Some("a".repeat(40));
        let refused = client.report(report.clone()).await.unwrap_err();
        let expected = (Code::InvalidArgument, RefusalReason::CommitNotTaken);
        assert_eq!(told(&refused), expected);
        report.commit = None;
        for _ in 0..2 {
            let accepted = client.report(report.clone()).await.unwrap();
            assert_eq!(accepted.into_inner(), ReportResponse::default());
        }

        client.next_task(NextTaskRequest {}).await.unwrap();
        let read = client.get_attachment(GetAttachmentRequest { attachment_id: 2 });
        let refused = read.await.unwrap_err();
        let expected = (Code::PermissionDenied, RefusalReason::NotAllowed);
        assert_eq!(told(&refused), expected);
        let nowhere = GetAttachmentRequest { attachment_id: 99 };
        let same = client.get_attachment(nowhere).await.unwrap_err();
        assert_eq!(same.message(), refused.message());
        assert_eq!(same.details(), refused.details());
    }

    async fn details(served: &Served) -> Vec<(RefusalRowKind, u64, String)> {
        let rows = served.coordinator.refusals().await.unwrap();
        rows.into_iter()
            .map(|row| {
                assert_eq!(row.worker, "ada");
                let call = row.call.unwrap_or("-".into());
                let reason = row.reason.map_or("-", |reason| reason.as_str_name());
                let task = row.task.map_or("-".into(), |task| task.to_string());
                let field = row.field.unwrap_or("-".into());
                let reason = reason.trim_start_matches("REFUSAL_REASON_");
                (
                    row.kind,
                    row.count,
                    format!("{call} {reason} {task} {field}"),
                )
            })
            .collect()
    }

    const METRICS: &str = "/opentelemetry.proto.collector.metrics.v1.MetricsService/Export";
    const TRACES: &str = "/opentelemetry.proto.collector.trace.v1.TraceService/Export";
    const OTHER_LOGS: &str = "/opentelemetry.proto.collector.logs.v1.LogsService/Import";
    const UNKNOWN_FIELD: &str = "\x78\x01";

    const ONE_MIB: usize = 1_048_576;

    fn export(registration: &Registration) -> Sent {
        Sent {
            path: EXPORT_PATH,
            version: 0,
            body: framed(UNKNOWN_FIELD),
            ..Sent::hello(registration)
        }
    }

    #[tokio::test]
    async fn an_export_passes_every_check_but_the_version_and_what_is_strict() {
        let served = Served::new(Clock::system()).await;
        let ada = coordinator_with_tasks(&served).await;
        let largest = framed(&UNKNOWN_FIELD.repeat(ONE_MIB / 2));
        for body in [framed(""), framed(UNKNOWN_FIELD), largest] {
            let taken = Sent {
                body,
                ..export(&ada)
            };
            assert_eq!(taken.answer(ada.port).await.code(), Code::Ok);
        }
        let unknown_call = (RefusalKind::UnknownCall, None);
        let malformed = |reason| (RefusalKind::Malformed, Some(reason));
        let guess = |sent: &mut Sent| sent.authorization = "Bearer guess".into();
        let too_long = |sent: &mut Sent| sent.body = framed(&"x".repeat(ONE_MIB + 1));
        let cases: [(fn(&mut Sent), _, _); 12] = [
            (guess, (RefusalKind::Identity, None), "Export - - -"),
            (
                |sent| sent.encoding = Some("gzip"),
                unknown_call,
                "Export - - -",
            ),
            (|sent| sent.path = METRICS, unknown_call, "- - - -"),
            (|sent| sent.path = TRACES, unknown_call, "- - - -"),
            (|sent| sent.path = OTHER_LOGS, unknown_call, "- - - -"),
            (too_long, (RefusalKind::Size, None), "Export - - -"),
            (
                |sent| sent.content_type = "application/json",
                malformed(RefusalReason::NotGrpc),
                "Export NOT_GRPC - -",
            ),
            (
                |sent| sent.method = "PUT",
                malformed(RefusalReason::NotGrpc),
                "Export NOT_GRPC - -",
            ),
            (
                |sent| sent.body = framed("").repeat(2),
                malformed(RefusalReason::NotOneMessage),
                "Export NOT_ONE_MESSAGE - -",
            ),
            (
                |sent| sent.body = framed("\x0a\x09private"),
                malformed(RefusalReason::NotProtobuf),
                "Export NOT_PROTOBUF - -",
            ),
            (
                |sent| sent.path = HELLO,
                (RefusalKind::Version, Some(RefusalReason::Version)),
                "Hello VERSION - -",
            ),
            (
                |sent| (sent.path, sent.version) = (HELLO, PROTOCOL_VERSION),
                malformed(RefusalReason::NotCanonical),
                "Hello NOT_CANONICAL - -",
            ),
        ];
        for (change, expected, recorded) in cases {
            let mut sent = export(&ada);
            change(&mut sent);
            let answer = sent.answer(ada.port).await;
            assert_eq!(kind_and_reason(&answer), expected, "{recorded}");
            let rows = details(&served).await;
            assert!(rows.iter().any(|row| row.2 == recorded), "{rows:?}");
        }
        let rows = details(&served).await;
        let counts: Vec<_> = rows.iter().map(|row| (row.0, row.1)).collect();
        let expected = [
            (RefusalRowKind::Identity, 1),
            (RefusalRowKind::UnknownCall, 4),
            (RefusalRowKind::Version, 1),
            (RefusalRowKind::Size, 1),
            (RefusalRowKind::Malformed, 5),
        ];
        assert_eq!(counts, expected);
        let unseen = served.coordinator.unseen_refusals().await.unwrap();
        assert_eq!(unseen, expected.len());
    }

    #[tokio::test]
    async fn exports_have_a_rate_of_their_own() {
        let (time, clock) = Clock::set_at(Timestamp::UNIX_EPOCH);
        let config = Config {
            worker_calls_per_minute: 1,
            ..Config::default()
        };
        let served = Served::configured(clock, config).await;
        let ada = coordinator_with_tasks(&served).await;
        let grace = served
            .coordinator
            .register_worker(new_worker("grace"), Door::Socket);
        let grace = grace.await.unwrap();
        let confirmed = served.coordinator.confirm_worker(&grace.name, Door::Socket);
        confirmed.await.unwrap();
        hello(&ada).await;
        let take = async |count| {
            for _ in 0..count {
                let taken = export(&ada).answer(ada.port).await;
                assert_eq!(taken.code(), Code::Ok);
            }
            let refused = export(&ada).answer(ada.port).await;
            let expected = (Code::ResourceExhausted, RefusalReason::TooManyCalls);
            assert_eq!(told(&refused), expected);
            Refusal::from_status(&refused).unwrap().wait()
        };
        let second = Duration::from_secs(1);
        assert_eq!(take(20).await, Some(second));
        assert_eq!(
            export(&grace).answer(grace.port).await.code(),
            Code::Ok,
            "one Worker's exports are not another's"
        );
        time.pass(second * 3);
        assert_eq!(take(3).await, Some(second));
        time.pass(second * 60);
        hello(&ada).await;
        assert_eq!(take(20).await, Some(second));
    }

    #[tokio::test]
    async fn every_refusal_is_recorded_and_no_byte_the_worker_sent() {
        let config = Config {
            attachments_per_claim: 1,
            ..Config::default()
        };
        let served = Served::configured(Clock::system(), config).await;
        let ada = coordinator_with_tasks(&served).await;
        let hello = Sent::hello(&ada);
        for path in [HELLO, NO_SUCH_METHOD] {
            let mut sent = hello.clone();
            (sent.authorization, sent.path) = ("Bearer guess".into(), path);
            sent.answer(ada.port).await;
        }
        for path in [NO_SUCH_SERVICE, NO_SUCH_METHOD, GET_STATUS] {
            let mut sent = hello.clone();
            sent.path = path;
            sent.answer(ada.port).await;
        }
        let mut sent = hello.clone();
        sent.encoding = Some("gzip");
        sent.answer(ada.port).await;
        let mut sent = hello.clone();
        sent.version = PROTOCOL_VERSION + 1;
        sent.answer(ada.port).await;
        let mut sent = hello.clone();
        sent.body = framed(&"x".repeat(MESSAGE_CAP + 1));
        sent.answer(ada.port).await;
        for body in [String::new(), framed("\x78\x01")] {
            let mut sent = hello.clone();
            sent.body = body;
            sent.answer(ada.port).await;
        }

        let mut client = client(&ada).await;
        let mut uploads = uploads(&ada).await;
        client.next_task(NextTaskRequest {}).await.unwrap();
        let read = client.get_task(GetTaskRequest { task_id: 4_242 }).await;
        read.unwrap_err();
        let label = worker::AttachmentLabel::Plan;
        let blank = uploads.add_attachment(document(1, label, " ")).await;
        blank.unwrap_err();
        let added = uploads.add_attachment(document(1, label, "- How")).await;
        added.unwrap();
        let one_more = uploads.add_attachment(document(1, label, "- More")).await;
        one_more.unwrap_err();
        let plan = PlanRequest {
            task_id: 1,
            plan_attachment_id: 1,
            changes: vec![],
        };
        client.plan(plan).await.unwrap_err();

        let expected = [
            (RefusalRowKind::Identity, 2, "- - - -"),
            (RefusalRowKind::UnknownCall, 4, "Hello - - -"),
            (RefusalRowKind::Version, 1, "Hello VERSION - -"),
            (RefusalRowKind::Size, 1, "Hello - - -"),
            (RefusalRowKind::Malformed, 3, "AddAttachment FIELD - text"),
            (RefusalRowKind::NotAllowed, 1, "GetTask NOT_ALLOWED - -"),
            (
                RefusalRowKind::Count,
                1,
                "AddAttachment TOO_MANY_ATTACHMENTS 1 -",
            ),
            (
                RefusalRowKind::OutOfOrder,
                1,
                "Plan START_NOT_CONFIRMED 1 -",
            ),
        ]
        .map(|(kind, count, detail)| (kind, count, detail.to_owned()));
        assert_eq!(details(&served).await, expected);

        let mut unknown = hello;
        unknown.path = NO_SUCH_METHOD;
        unknown.answer(ada.port).await;
        let no_name = (RefusalRowKind::UnknownCall, 5, "- - - -".to_owned());
        assert_eq!(details(&served).await[1], no_name);
    }

    #[tokio::test]
    async fn an_expired_deadline_and_a_refusal_on_the_socket_are_not_recorded() {
        let served = Served::new(Clock::system()).await;
        let ada = coordinator_with_tasks(&served).await;
        let pool = served.coordinator.store.pool();
        let holds_up_every_call = pool.begin_with("BEGIN IMMEDIATE").await.unwrap();
        let mut request = Request::new(HelloRequest {});
        let deadline = "50m".parse().unwrap();
        request.metadata_mut().insert("grpc-timeout", deadline);
        let expired = client(&ada).await.hello(request).await.unwrap_err();
        assert_eq!(expired.code(), Code::Cancelled);
        holds_up_every_call.rollback().await.unwrap();

        let channel = served.host_channel().await;
        let status = HostServiceClient::new(channel)
            .get_status(host::GetStatusRequest {})
            .await;
        assert_eq!(status.unwrap_err().code(), Code::FailedPrecondition);
        assert_eq!(details(&served).await, []);
    }

    struct NeverWhole(Option<Bytes>);

    impl HttpBody for NeverWhole {
        type Data = Bytes;
        type Error = Status;

        fn poll_frame(
            mut self: Pin<&mut Self>,
            _: &mut Context<'_>,
        ) -> Poll<Option<Result<Frame<Bytes>, Status>>> {
            match self.0.take() {
                Some(part) => Poll::Ready(Some(Ok(Frame::data(part)))),
                None => Poll::Pending,
            }
        }
    }

    #[tokio::test]
    async fn a_call_the_worker_gave_up_part_way_is_not_recorded() {
        let clock = Clock::system();
        let served = Served::new(clock.clone()).await;
        let ada = coordinator_with_tasks(&served).await;
        let mut channel = channel(ada.port).await;
        let request = |body| {
            http::Request::builder()
                .method("POST")
                .uri(HELLO)
                .header("authorization", bearer(&ada))
                .header("content-type", "application/grpc")
                .header(PROTOCOL_VERSION_HEADER, PROTOCOL_VERSION)
                .body(body)
                .unwrap()
        };
        for _ in 0..5 {
            let half = framed("0123456789").into_bytes()[..10].to_vec();
            let half = Body::new(NeverWhole(Some(half.into())));
            poll_fn(|context| channel.poll_ready(context))
                .await
                .unwrap();
            let call = channel.call(request(half));
            tokio::select! {
                answer = call => panic!("half a message was answered: {answer:?}"),
                () = clock.sleep(Duration::from_millis(50)) => {}
            }
        }
        poll_fn(|context| channel.poll_ready(context))
            .await
            .unwrap();
        let empty = Body::new(String::new());
        channel.call(request(empty)).await.unwrap();
        let expected = (
            RefusalRowKind::Malformed,
            1,
            "Hello NOT_ONE_MESSAGE - -".to_owned(),
        );
        assert_eq!(details(&served).await, [expected]);
    }

    #[tokio::test]
    async fn a_worker_over_its_rate_is_told_how_long_to_wait() {
        let (time, clock) = Clock::set_at(Timestamp::UNIX_EPOCH);
        let config = Config {
            worker_calls_per_minute: 2,
            ..Config::default()
        };
        let served = Served::configured(clock, config).await;
        let ada = coordinator_with_tasks(&served).await;
        let grace = served
            .coordinator
            .register_worker(new_worker("grace"), Door::Socket);
        let grace = grace.await.unwrap();
        let mut wrong_token = Sent::hello(&ada);
        wrong_token.authorization = "Bearer guess".into();
        let mut unknown_call = Sent::hello(&ada);
        unknown_call.path = NO_SUCH_METHOD;
        for not_counted in [&wrong_token, &unknown_call, &wrong_token, &unknown_call] {
            not_counted.clone().answer(ada.port).await;
        }
        for _ in 0..2 {
            hello(&ada).await;
        }
        let mut old_version = Sent::hello(&ada);
        old_version.version = PROTOCOL_VERSION - 1;
        let seconds = Duration::from_secs;
        for (passed, wait) in [(0, 30), (12, 18)] {
            time.pass(seconds(passed));
            for sent in [&old_version, &Sent::hello(&ada)] {
                let refused = sent.clone().answer(ada.port).await;
                let expected = (Code::ResourceExhausted, RefusalReason::TooManyCalls);
                assert_eq!(told(&refused), expected);
                let detail = Refusal::from_status(&refused).unwrap();
                assert_eq!(detail.wait(), Some(seconds(wait)));
            }
        }
        let identity = (RefusalKind::Identity, None);
        let answer = wrong_token.answer(ada.port).await;
        assert_eq!(kind_and_reason(&answer), identity);
        let answer = unknown_call.answer(ada.port).await;
        assert_eq!(answer.code(), Code::Unimplemented);
        hello(&grace).await;

        time.pass(seconds(18));
        hello(&ada).await;
        let expected = [
            (RefusalRowKind::Identity, 3, "Hello - - -"),
            (RefusalRowKind::UnknownCall, 3, "- - - -"),
            (RefusalRowKind::Rate, 4, "Hello TOO_MANY_CALLS - -"),
        ]
        .map(|(kind, count, detail)| (kind, count, detail.to_owned()));
        assert_eq!(details(&served).await, expected);
    }

    #[tokio::test]
    async fn losing_the_hold_is_an_ordinary_answer_to_every_call_that_names_the_task() {
        let served = Served::new(Clock::system()).await;
        let ada = coordinator_with_tasks(&served).await;
        let coordinator = &served.coordinator;
        let mut client = client(&ada).await;
        let mut uploads = uploads(&ada).await;
        for (task_id, title, end) in [
            (1, "One", worker::ClaimEnd::Released),
            (1, "One", worker::ClaimEnd::Cancelled),
            (2, "Secret", worker::ClaimEnd::Cancelled),
        ] {
            client.next_task(NextTaskRequest {}).await.unwrap();
            let reason = None;
            if end == worker::ClaimEnd::Released {
                let release = ReleaseTaskRequest {
                    id: task_id,
                    reason,
                };
                let release = release.try_into().unwrap();
                let released = coordinator.release_task(&release, Door::Socket);
                released.await.unwrap();
            } else {
                let cancel = CancelTaskRequest {
                    id: task_id,
                    reason,
                };
                let cancel = cancel.try_into().unwrap();
                let cancelled = coordinator.cancel_task(&cancel, Door::Socket);
                cancelled.await.unwrap();
            }
            let lost = Some(worker::LostTask {
                id: task_id,
                title: title.into(),
                end: end.into(),
            });

            let confirmed = client.confirm_start(ConfirmStartRequest { task_id }).await;
            let expected = ConfirmStartResponse {
                is_held_by_caller: false,
                no_longer_held: lost.clone(),
            };
            assert_eq!(confirmed.unwrap().into_inner(), expected);
            let read = client.get_task(GetTaskRequest { task_id }).await;
            let expected = GetTaskResponse {
                no_longer_held: lost.clone(),
                ..Default::default()
            };
            assert_eq!(read.unwrap().into_inner(), expected);
            let more = document(task_id, worker::AttachmentLabel::Plan, "- More");
            let added = uploads.add_attachment(more).await;
            let expected = AddAttachmentResponse {
                no_longer_held: lost.clone(),
                ..Default::default()
            };
            assert_eq!(added.unwrap().into_inner(), expected);
            let plan = PlanRequest {
                task_id,
                plan_attachment_id: 1,
                changes: vec![],
            };
            let expected = PlanResponse {
                no_longer_held: lost.clone(),
                ..Default::default()
            };
            let planned = client.plan(plan).await.unwrap();
            assert_eq!(planned.into_inner(), expected);
            let declaration = DeclareRequest {
                task_id,
                change: "api".into(),
                touches_interface: true,
                ..Default::default()
            };
            let expected = DeclareResponse {
                no_longer_held: lost.clone(),
                ..Default::default()
            };
            let declared = client.declare(declaration).await.unwrap();
            assert_eq!(declared.into_inner(), expected);
            let report = ReportRequest {
                task_id,
                report_attachment_id: 1,
                commit: None,
                branch: None,
            };
            let expected = ReportResponse {
                is_held_by_caller: false,
                no_longer_held: lost.clone(),
            };
            let reported = client.report(report).await.unwrap();
            assert_eq!(reported.into_inner(), expected);
            let expected = CheckInResponse {
                held: None,
                last_held: lost,
            };
            let standing = client.check_in(CheckInRequest {}).await.unwrap();
            assert_eq!(standing.into_inner(), expected);
        }
        assert_eq!(details(&served).await, []);
    }

    #[tokio::test]
    async fn losing_the_hold_is_an_ordinary_answer_to_a_worker_that_is_stuck() {
        let served = Served::new(Clock::system()).await;
        let ada = coordinator_with_tasks(&served).await;
        let mut client = client(&ada).await;
        client.next_task(NextTaskRequest {}).await.unwrap();
        let release = ReleaseTaskRequest {
            id: 1,
            reason: None,
        };
        let release = release.try_into().unwrap();
        let released = served.coordinator.release_task(&release, Door::Socket);
        released.await.unwrap();
        let lost = Some(worker::LostTask {
            id: 1,
            title: "One".into(),
            end: worker::ClaimEnd::Released.into(),
        });
        let said = client.stuck(stuck(1, "What for?")).await.unwrap();
        let expected = StuckResponse {
            is_held_by_caller: false,
            no_longer_held: lost.clone(),
        };
        assert_eq!(said.into_inner(), expected);
        let resumed = client.resume(ResumeRequest { task_id: 1 }).await.unwrap();
        let expected = ResumeResponse {
            is_held_by_caller: false,
            no_longer_held: lost.clone(),
        };
        assert_eq!(resumed.into_inner(), expected);
        let wait = WaitRequest {
            task_id: 1,
            hold_ms: 1,
        };
        let expected = WaitResponse {
            no_longer_held: lost.clone(),
            ..Default::default()
        };
        assert_eq!(client.wait(wait).await.unwrap().into_inner(), expected);
        assert_eq!(details(&served).await, []);
    }

    #[tokio::test]
    async fn being_stuck_and_waiting_are_answered_over_the_port() {
        let config = Config {
            worker_calls_per_minute: 1_000,
            ..Config::default()
        };
        let served = Served::configured(Clock::system(), config).await;
        let ada = coordinator_with_tasks(&served).await;
        let mut client = client(&ada).await;
        client.next_task(NextTaskRequest {}).await.unwrap();
        let wait = |hold_ms| WaitRequest {
            task_id: 1,
            hold_ms,
        };
        let ended = |end: WaitEnd| WaitResponse {
            is_held_by_caller: true,
            end: end.into(),
            ..Default::default()
        };
        let waited = client.wait(wait(540_000)).await.unwrap().into_inner();
        assert_eq!(waited, ended(WaitEnd::NotWaiting));
        for _ in 0..2 {
            let said = client.stuck(stuck(1, "What for?")).await.unwrap();
            assert!(said.into_inner().is_held_by_caller);
        }
        let waited = client.wait(wait(1)).await.unwrap().into_inner();
        assert_eq!(waited, ended(WaitEnd::NothingYet));
        let text = "- For speed".into();
        let guidance = host::AddGuidanceRequest { id: 1, text };
        let guidance = brig_domain::NewGuidance::checked(guidance, 100).unwrap();
        let added = served.coordinator.add_guidance(&guidance, Door::Socket);
        let id = added.await.unwrap().0;
        let waited = client.wait(wait(540_000)).await.unwrap().into_inner();
        let expected = WaitResponse {
            attachment_id: Some(id),
            ..ended(WaitEnd::AttachmentAdded)
        };
        assert_eq!(waited, expected);
        let read = GetAttachmentRequest { attachment_id: id };
        let read = client.get_attachment(read).await.unwrap().into_inner();
        let attachment = read.attachment.unwrap();
        assert_eq!(attachment.label(), worker::AttachmentLabel::Guidance);
        assert_eq!((attachment.worker, &*read.text), (None, "- For speed"));
        for _ in 0..2 {
            let resumed = client.resume(ResumeRequest { task_id: 1 }).await.unwrap();
            assert!(resumed.into_inner().is_held_by_caller);
        }

        for number in 2..=100 {
            let said = client.stuck(stuck(1, &number.to_string())).await;
            said.unwrap();
        }
        let refused = client.stuck(stuck(1, "101")).await.unwrap_err();
        let expected = (Code::ResourceExhausted, RefusalReason::TooManyStuckReasons);
        assert_eq!(told(&refused), expected);
        for (refused, reason, field) in [
            (
                client.wait(wait(0)).await.err(),
                RefusalReason::Field,
                "hold_ms",
            ),
            (
                client.wait(wait(540_001)).await.err(),
                RefusalReason::Field,
                "hold_ms",
            ),
            (
                client.stuck(stuck(1, &"x".repeat(2_001))).await.err(),
                RefusalReason::TextTooLong,
                "reason",
            ),
        ] {
            let refused = refused.unwrap();
            assert_eq!(told(&refused), (Code::InvalidArgument, reason));
            let detail = Refusal::from_status(&refused).unwrap();
            assert_eq!(detail.field.as_deref(), Some(field));
        }
        let expected = [
            (RefusalRowKind::Malformed, 3, "Stuck TEXT_TOO_LONG - reason"),
            (RefusalRowKind::Count, 1, "Stuck TOO_MANY_STUCK_REASONS 1 -"),
        ]
        .map(|(kind, count, detail)| (kind, count, detail.to_owned()));
        assert_eq!(details(&served).await, expected);
    }

    #[tokio::test]
    async fn a_held_wait_is_told_to_try_again_when_the_coordinator_stops() {
        let served = Served::new(Clock::system()).await;
        let ada = coordinator_with_tasks(&served).await;
        let mut client = client(&ada).await;
        client.next_task(NextTaskRequest {}).await.unwrap();
        client.stuck(stuck(1, "What for?")).await.unwrap();
        let wait = WaitRequest {
            task_id: 1,
            hold_ms: 540_000,
        };
        let waiting = tokio::spawn(async move { client.wait(wait).await });
        while !served.coordinator.waits.is_held(1) {
            assert!(!waiting.is_finished());
            tokio::task::yield_now().await;
        }
        let _served = served.restart(async || {}).await;
        let refused = waiting.await.unwrap().unwrap_err();
        assert_eq!(told(&refused), (Code::Unavailable, RefusalReason::Stopping));
    }

    #[tokio::test]
    async fn a_database_that_fails_is_the_coordinators_fault() {
        let served = Served::new(Clock::system()).await;
        let ada = coordinator_with_tasks(&served).await;
        let mut client = client(&ada).await;
        served.coordinator.store.close().await;
        let refused = client.next_task(NextTaskRequest {}).await.unwrap_err();
        let expected = (Code::Internal, RefusalReason::CoordinatorFailed);
        assert_eq!(told(&refused), expected);
    }

    #[tokio::test]
    async fn a_worker_keeps_its_port_and_token_over_a_restart() {
        let served = Served::new(Clock::system()).await;
        let coordinator = &served.coordinator;
        let ada = coordinator
            .register_worker(new_worker("ada"), Door::Socket)
            .await
            .unwrap();
        let _served = served.restart(async || {}).await;
        assert_eq!(hello(&ada).await.worker_name, "ada");
    }
}
