use anyhow::{Context, Result, bail};
use brig_proto::send_protocol_version;
use brig_proto::worker::attachment_service_client::AttachmentServiceClient;
use brig_proto::worker::next_task_response::Answer;
use brig_proto::worker::worker_service_client::WorkerServiceClient;
use brig_proto::worker::{
    AddAttachmentRequest, AttachmentLabel, ChangeInVerdict, ChangeValues, ChecksRequest,
    ChecksResult, ConfirmStartRequest, HeldTask, ImplementRequest, JudgementCall,
    JudgementCallKind, NextTaskRequest, PlanRequest, PlannedChange, Recommendation, ReportRequest,
    RiskLevel, StuckRequest, VerdictRequest,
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
    moves: WorkerServiceClient<InterceptedService<Channel, Headers>>,
    attachments: AttachmentServiceClient<InterceptedService<Channel, Headers>>,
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
        let headers = Headers(format!("Bearer {}", worker.token).parse()?);
        Ok(Self {
            moves: WorkerServiceClient::with_interceptor(channel.clone(), headers.clone()),
            attachments: AttachmentServiceClient::with_interceptor(channel, headers),
        })
    }

    pub async fn takes_a_task(&mut self) -> Result<i64> {
        let next = self.moves.next_task(NextTaskRequest {}).await?.into_inner();
        let Some(Answer::NewlyClaimed(HeldTask { task, .. })) = next.answer else {
            bail!("the Worker was handed no Task");
        };
        let summary = task.and_then(|task| task.summary);
        let task_id = summary.context("the Task has no summary")?.id;
        let start = ConfirmStartRequest { task_id };
        self.moves.confirm_start(start).await?;
        Ok(task_id)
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
        let request = PlanRequest {
            task_id,
            plan_attachment_id: self.attaches(task_id, AttachmentLabel::Plan).await?,
            changes: changes.collect(),
        };
        self.moves.plan(request).await?;
        Ok(())
    }

    pub async fn reports(&mut self, task_id: i64) -> Result<()> {
        self.plans(task_id, &[]).await?;
        let request = ReportRequest {
            task_id,
            report_attachment_id: self.attaches(task_id, AttachmentLabel::Report).await?,
            ..Default::default()
        };
        self.moves.report(request).await?;
        Ok(())
    }

    pub async fn builds(&mut self, task_id: i64, base: &str, head: &str) -> Result<()> {
        self.plans(task_id, &[CHANGE]).await?;
        let request = ImplementRequest {
            task_id,
            change: CHANGE.into(),
            base: Some(base.into()),
            head: head.into(),
            evidence_attachment_id: self.attaches(task_id, AttachmentLabel::Evidence).await?,
        };
        self.moves.implement(request).await?;
        Ok(())
    }

    pub async fn fails_its_checks(&mut self, task_id: i64, commit: &str) -> Result<()> {
        let request = ChecksRequest {
            task_id,
            change: CHANGE.into(),
            commit: commit.into(),
            result: ChecksResult::Fail.into(),
            checks_attachment_id: self.attaches(task_id, AttachmentLabel::Checks).await?,
        };
        self.moves.checks(request).await?;
        Ok(())
    }

    pub async fn asks_for_a_review(&mut self, task_id: i64, commit: &str) -> Result<()> {
        let label = AttachmentLabel::VerdictReasons;
        let request = VerdictRequest {
            task_id,
            recommendation: Recommendation::ReviewFirst.into(),
            changes: vec![ChangeInVerdict {
                change: CHANGE.into(),
                commit: Some(commit.into()),
                should_be_read: true,
                ..Default::default()
            }],
            reasons_attachment_id: self.attaches(task_id, label).await?,
        };
        self.moves.verdict(request).await?;
        Ok(())
    }

    pub async fn is_stuck(&mut self, task_id: i64) -> Result<()> {
        let reason = WRITTEN_BY_A_WORKER.into();
        self.moves.stuck(StuckRequest { task_id, reason }).await?;
        Ok(())
    }

    async fn attaches(&mut self, task_id: i64, label: AttachmentLabel) -> Result<i64> {
        let text = format!("- {WRITTEN_BY_A_WORKER}");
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
