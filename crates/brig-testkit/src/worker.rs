use anyhow::{Context, Result, bail, ensure};
use brig_proto::otlp::ExportLogsServiceRequest;
use brig_proto::otlp::logs_service_client::LogsServiceClient;
use brig_proto::send_protocol_version;
use brig_proto::worker::attachment_service_client::AttachmentServiceClient;
use brig_proto::worker::next_task_response::Answer;
use brig_proto::worker::worker_service_client::WorkerServiceClient;
use brig_proto::worker::{
    AddAttachmentRequest, AttachmentLabel, ChangeInVerdict, ChangeValues, ChecksRequest,
    ChecksResult, ConfirmStartRequest, GetTaskRequest, HeldTask, ImplementRequest, JudgementCall,
    JudgementCallKind, NextTaskRequest, OpenedChange, OpenedRequest, PlanRequest, PlannedChange,
    Recommendation, ReportRequest, ReviewResult, Reviewer, ReviewerResult, RiskLevel,
    SelfReviewRequest, StuckRequest, VerdictRequest,
};
use tonic::metadata::{Ascii, MetadataValue};
use tonic::service::Interceptor;
use tonic::service::interceptor::InterceptedService;
use tonic::transport::{Channel, Endpoint};
use tonic::{Request, Status};

use crate::scenario::LiveWorker;

pub const WRITTEN_BY_A_WORKER: &str = "Written by a Worker";
const CHANGE: &str = "named-by-a-worker";

pub struct CallingWorker {
    pub said: String,
    moves: WorkerServiceClient<InterceptedService<Channel, Headers>>,
    attachments: AttachmentServiceClient<InterceptedService<Channel, Headers>>,
    claude_code: LogsServiceClient<InterceptedService<Channel, TokenAlone>>,
}

#[derive(Clone)]
struct TokenAlone(MetadataValue<Ascii>);

impl Interceptor for TokenAlone {
    fn call(&mut self, mut request: Request<()>) -> Result<Request<()>, Status> {
        let metadata = request.metadata_mut();
        metadata.insert("authorization", self.0.clone());
        Ok(request)
    }
}

#[derive(Clone)]
struct Headers(MetadataValue<Ascii>);

impl Interceptor for Headers {
    fn call(&mut self, mut request: Request<()>) -> Result<Request<()>, Status> {
        let metadata = request.metadata_mut();
        metadata.insert("authorization", self.0.clone());
        send_protocol_version(request)
    }
}

impl CallingWorker {
    pub async fn connect(worker: &LiveWorker) -> Result<Self> {
        let endpoint = Endpoint::from_shared(format!("http://127.0.0.1:{}", worker.port))?;
        let channel = endpoint.connect().await?;
        let authorization: MetadataValue<_> = format!("Bearer {}", worker.token).parse()?;
        let headers = Headers(authorization.clone());
        let token_alone = TokenAlone(authorization);
        Ok(Self {
            said: WRITTEN_BY_A_WORKER.into(),
            moves: WorkerServiceClient::with_interceptor(channel.clone(), headers.clone()),
            attachments: AttachmentServiceClient::with_interceptor(channel.clone(), headers),
            claude_code: LogsServiceClient::with_interceptor(channel, token_alone),
        })
    }

    pub async fn exports_usage(&mut self, export: ExportLogsServiceRequest) -> Result<()> {
        self.claude_code.export(export).await?;
        Ok(())
    }

    pub async fn takes_a_task(&mut self) -> Result<i64> {
        let next = self.moves.next_task(NextTaskRequest {}).await?.into_inner();
        let Some(Answer::NewlyClaimed(HeldTask { task, .. })) = next.answer else {
            bail!("the Worker was handed no Task");
        };
        let summary = task.and_then(|task| task.summary);
        let task_id = summary.context("the Task has no summary")?.id;
        self.starts(task_id).await?;
        Ok(task_id)
    }

    pub async fn starts(&mut self, task_id: i64) -> Result<()> {
        let start = ConfirmStartRequest { task_id };
        self.moves.confirm_start(start).await?;
        Ok(())
    }

    pub async fn plans(&mut self, task_id: i64, changes: &[&str]) -> Result<()> {
        let changes = changes.iter().map(|&key| PlannedChange {
            key: key.into(),
            values: Some(ChangeValues {
                risk_level: RiskLevel::Low.into(),
                judgement_calls: vec![JudgementCall {
                    kind: JudgementCallKind::Design.into(),
                    chosen: WRITTEN_BY_A_WORKER.into(),
                    rejected: WRITTEN_BY_A_WORKER.into(),
                }],
                ..Default::default()
            }),
        });
        self.plans_changes(task_id, changes.collect()).await
    }

    pub async fn plans_changes(&mut self, task_id: i64, changes: Vec<PlannedChange>) -> Result<()> {
        let request = PlanRequest {
            task_id,
            plan_attachment_id: self.attaches(task_id, AttachmentLabel::Plan).await?,
            changes,
        };
        self.moves.plan(request).await?;
        Ok(())
    }

    pub async fn reports(&mut self, task_id: i64) -> Result<()> {
        self.plans(task_id, &[]).await?;
        self.reports_what_it_planned(task_id).await
    }

    pub async fn reports_what_it_planned(&mut self, task_id: i64) -> Result<()> {
        let request = ReportRequest {
            task_id,
            report_attachment_id: self.attaches(task_id, AttachmentLabel::Report).await?,
            ..Default::default()
        };
        self.moves.report(request).await?;
        Ok(())
    }

    pub async fn reports_with_a_prototype(
        &mut self,
        task_id: i64,
        commit: &str,
        branch: &str,
    ) -> Result<()> {
        self.plans(task_id, &[]).await?;
        let request = ReportRequest {
            task_id,
            report_attachment_id: self.attaches(task_id, AttachmentLabel::Report).await?,
            commit: Some(commit.into()),
            branch: Some(branch.into()),
        };
        self.moves.report(request).await?;
        Ok(())
    }

    pub async fn reports_too_soon(&mut self, task_id: i64) -> Result<()> {
        let request = ReportRequest {
            task_id,
            report_attachment_id: self.attaches(task_id, AttachmentLabel::Report).await?,
            ..Default::default()
        };
        let answer = self.moves.report(request).await;
        ensure!(answer.is_err(), "the report was taken with no plan");
        Ok(())
    }

    pub async fn asks_for_what_it_may_not_read(&mut self) -> Result<()> {
        let answer = self.moves.get_task(GetTaskRequest { task_id: 4_242 }).await;
        ensure!(answer.is_err(), "a Task that is not there was given");
        Ok(())
    }

    pub async fn builds(&mut self, task_id: i64, base: &str, head: &str) -> Result<()> {
        self.plans(task_id, &[CHANGE]).await?;
        self.implements(task_id, CHANGE, Some(base), head).await
    }

    pub async fn builds_again(&mut self, task_id: i64, base: &str, head: &str) -> Result<()> {
        self.implements(task_id, CHANGE, Some(base), head).await
    }

    pub async fn implements(
        &mut self,
        task_id: i64,
        change: &str,
        base: Option<&str>,
        head: &str,
    ) -> Result<()> {
        let request = ImplementRequest {
            task_id,
            change: change.into(),
            base: base.map(Into::into),
            head: head.into(),
            evidence_attachment_id: self.attaches(task_id, AttachmentLabel::Evidence).await?,
        };
        self.moves.implement(request).await?;
        Ok(())
    }

    pub async fn fails_its_checks(&mut self, task_id: i64, commit: &str) -> Result<()> {
        self.checks(task_id, CHANGE, commit, ChecksResult::Fail)
            .await
    }

    pub async fn checks(
        &mut self,
        task_id: i64,
        change: &str,
        commit: &str,
        result: ChecksResult,
    ) -> Result<()> {
        let request = ChecksRequest {
            task_id,
            change: change.into(),
            commit: commit.into(),
            result: result.into(),
            checks_attachment_id: self.attaches(task_id, AttachmentLabel::Checks).await?,
        };
        self.moves.checks(request).await?;
        Ok(())
    }

    pub async fn reviews(
        &mut self,
        task_id: i64,
        change: &str,
        results: &[(Reviewer, ReviewResult)],
    ) -> Result<()> {
        let attachment_id = self.attaches(task_id, AttachmentLabel::SelfReview).await?;
        let results = results.iter().map(|&(reviewer, result)| ReviewerResult {
            reviewer: reviewer.into(),
            result: result.into(),
            attachment_id,
        });
        let request = SelfReviewRequest {
            task_id,
            change: change.into(),
            results: results.collect(),
        };
        self.moves.self_review(request).await?;
        Ok(())
    }

    pub async fn asks_for_a_review(&mut self, task_id: i64, commit: &str) -> Result<()> {
        self.recommends(task_id, Recommendation::ReviewFirst, &[(CHANGE, commit)])
            .await
    }

    pub async fn recommends(
        &mut self,
        task_id: i64,
        recommendation: Recommendation,
        changes: &[(&str, &str)],
    ) -> Result<()> {
        let label = AttachmentLabel::VerdictReasons;
        let changes = changes.iter().map(|&(change, commit)| ChangeInVerdict {
            change: change.into(),
            commit: Some(commit.into()),
            should_be_read: true,
            ..Default::default()
        });
        let request = VerdictRequest {
            task_id,
            recommendation: recommendation.into(),
            changes: changes.collect(),
            reasons_attachment_id: self.attaches(task_id, label).await?,
        };
        self.moves.verdict(request).await?;
        Ok(())
    }

    pub async fn says_of_each(
        &mut self,
        task_id: i64,
        changes: Vec<ChangeInVerdict>,
    ) -> Result<()> {
        let label = AttachmentLabel::VerdictReasons;
        let request = VerdictRequest {
            task_id,
            recommendation: Recommendation::ReviewFirst.into(),
            changes,
            reasons_attachment_id: self.attaches(task_id, label).await?,
        };
        self.moves.verdict(request).await?;
        Ok(())
    }

    pub async fn opens(&mut self, task_id: i64, changes: Vec<OpenedChange>) -> Result<()> {
        let request = OpenedRequest { task_id, changes };
        self.moves.opened(request).await?;
        Ok(())
    }

    pub async fn is_stuck(&mut self, task_id: i64) -> Result<()> {
        let reason = WRITTEN_BY_A_WORKER.into();
        self.moves.stuck(StuckRequest { task_id, reason }).await?;
        Ok(())
    }

    async fn attaches(&mut self, task_id: i64, label: AttachmentLabel) -> Result<i64> {
        let text = format!("- {}", self.said);
        self.writes(task_id, label, &text).await
    }

    pub async fn writes(
        &mut self,
        task_id: i64,
        label: AttachmentLabel,
        text: &str,
    ) -> Result<i64> {
        let request = AddAttachmentRequest {
            task_id,
            label: label.into(),
            text: text.into(),
            change: None,
        };
        let added = self.attachments.add_attachment(request).await?;
        Ok(added.into_inner().attachment_id)
    }
}
