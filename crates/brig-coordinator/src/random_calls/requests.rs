use brig_proto::worker::{
    AddAttachmentRequest, ChangeValues, CheckInRequest, ChecksRequest, ConfirmStartRequest,
    DeclareRequest, GetAttachmentRequest, GetTaskRequest, HelloRequest, ImplementRequest,
    ListProjectTasksRequest, NextTaskRequest, OpenedRequest, PlanRequest, ReportRequest,
    ResumeRequest, SelfReviewRequest, StuckRequest, VerdictRequest, WaitRequest,
};

pub const NOWHERE: i64 = 999_999;

#[derive(Debug, Clone, PartialEq)]
pub enum Request {
    Hello(HelloRequest),
    NextTask(NextTaskRequest),
    ConfirmStart(ConfirmStartRequest),
    CheckIn(CheckInRequest),
    Wait(WaitRequest),
    Stuck(StuckRequest),
    Resume(ResumeRequest),
    ListProjectTasks(ListProjectTasksRequest),
    GetTask(GetTaskRequest),
    GetAttachment(GetAttachmentRequest),
    Declare(DeclareRequest),
    Plan(PlanRequest),
    Implement(ImplementRequest),
    Checks(ChecksRequest),
    SelfReview(SelfReviewRequest),
    Verdict(VerdictRequest),
    Opened(OpenedRequest),
    Report(ReportRequest),
    AddAttachment(AddAttachmentRequest),
}

impl Request {
    pub const NAMES: [&str; 19] = [
        "Hello",
        "NextTask",
        "ConfirmStart",
        "CheckIn",
        "Wait",
        "Stuck",
        "Resume",
        "ListProjectTasks",
        "GetTask",
        "GetAttachment",
        "Declare",
        "Plan",
        "Implement",
        "Checks",
        "SelfReview",
        "Verdict",
        "Opened",
        "Report",
        "AddAttachment",
    ];

    pub fn name(&self) -> &'static str {
        let position = match self {
            Self::Hello(_) => 0,
            Self::NextTask(_) => 1,
            Self::ConfirmStart(_) => 2,
            Self::CheckIn(_) => 3,
            Self::Wait(_) => 4,
            Self::Stuck(_) => 5,
            Self::Resume(_) => 6,
            Self::ListProjectTasks(_) => 7,
            Self::GetTask(_) => 8,
            Self::GetAttachment(_) => 9,
            Self::Declare(_) => 10,
            Self::Plan(_) => 11,
            Self::Implement(_) => 12,
            Self::Checks(_) => 13,
            Self::SelfReview(_) => 14,
            Self::Verdict(_) => 15,
            Self::Opened(_) => 16,
            Self::Report(_) => 17,
            Self::AddAttachment(_) => 18,
        };
        Self::NAMES[position]
    }

    pub fn move_kind(&self) -> Option<&'static str> {
        Some(match self {
            Self::Plan(_) => "plan",
            Self::Implement(_) => "implement",
            Self::Checks(_) => "checks",
            Self::SelfReview(_) => "self-review",
            Self::Verdict(_) => "verdict",
            Self::Opened(_) => "opened",
            Self::Report(_) => "report",
            _ => return None,
        })
    }

    pub fn task(&mut self) -> Option<&mut i64> {
        Some(match self {
            Self::ConfirmStart(request) => &mut request.task_id,
            Self::Wait(request) => &mut request.task_id,
            Self::Stuck(request) => &mut request.task_id,
            Self::Resume(request) => &mut request.task_id,
            Self::GetTask(request) => &mut request.task_id,
            Self::Declare(request) => &mut request.task_id,
            Self::Plan(request) => &mut request.task_id,
            Self::Implement(request) => &mut request.task_id,
            Self::Checks(request) => &mut request.task_id,
            Self::SelfReview(request) => &mut request.task_id,
            Self::Verdict(request) => &mut request.task_id,
            Self::Opened(request) => &mut request.task_id,
            Self::Report(request) => &mut request.task_id,
            Self::AddAttachment(request) => &mut request.task_id,
            Self::Hello(_)
            | Self::NextTask(_)
            | Self::CheckIn(_)
            | Self::ListProjectTasks(_)
            | Self::GetAttachment(_) => return None,
        })
    }

    pub fn attachments(&mut self) -> Vec<&mut i64> {
        match self {
            Self::GetAttachment(request) => vec![&mut request.attachment_id],
            Self::Plan(request) => vec![&mut request.plan_attachment_id],
            Self::Implement(request) => vec![&mut request.evidence_attachment_id],
            Self::Checks(request) => vec![&mut request.checks_attachment_id],
            Self::SelfReview(request) => {
                let results = request.results.iter_mut();
                results.map(|result| &mut result.attachment_id).collect()
            }
            Self::Verdict(request) => vec![&mut request.reasons_attachment_id],
            Self::Report(request) => vec![&mut request.report_attachment_id],
            _ => vec![],
        }
    }

    pub fn about(mut self, from: i64, to: i64) -> Self {
        let (words, instead) = (format!("-t{from}-"), format!("-t{to}-"));
        let (number, other) = (format!("/pull/{from}00"), format!("/pull/{to}00"));
        for text in self.texts() {
            *text = text.replace(&words, &instead).replace(&number, &other);
        }
        self
    }

    pub fn in_one_order(mut self) -> Self {
        match &mut self {
            Self::Plan(it) => {
                for values in it.changes.iter_mut().flat_map(|it| &mut it.values) {
                    values.sensitive_areas.sort_unstable();
                    values.custom_sensitive_areas.sort_unstable();
                }
            }
            Self::SelfReview(it) => it.results.sort_by_key(|result| result.reviewer),
            Self::Verdict(it) => {
                it.changes
                    .sort_by(|one, other| one.change.cmp(&other.change));
                for change in &mut it.changes {
                    change.causes.sort_unstable();
                }
            }
            Self::Opened(it) => it
                .changes
                .sort_by(|one, other| one.change.cmp(&other.change)),
            _ => {}
        }
        self
    }

    fn texts(&mut self) -> Vec<&mut String> {
        match self {
            Self::Stuck(it) => vec![&mut it.reason],
            Self::Declare(it) => {
                let mut texts = vec![&mut it.change];
                texts.extend(&mut it.custom_sensitive_areas);
                let calls = it.judgement_call.iter_mut();
                texts.extend(calls.flat_map(|call| [&mut call.chosen, &mut call.rejected]));
                texts
            }
            Self::Plan(it) => {
                let changes = it.changes.iter_mut();
                let texts = changes.flat_map(|change| {
                    let mut texts = vec![&mut change.key];
                    texts.extend(change.values.iter_mut().flat_map(texts_of));
                    texts
                });
                texts.collect()
            }
            Self::Implement(it) => vec![&mut it.change],
            Self::Checks(it) => vec![&mut it.change],
            Self::SelfReview(it) => vec![&mut it.change],
            Self::Verdict(it) => {
                let changes = it.changes.iter_mut();
                let texts = changes.flat_map(|change| {
                    let mut texts = vec![&mut change.change];
                    texts.extend(&mut change.files);
                    texts
                });
                texts.collect()
            }
            Self::Opened(it) => {
                let changes = it.changes.iter_mut();
                changes
                    .flat_map(|change| [&mut change.change, &mut change.url, &mut change.branch])
                    .collect()
            }
            Self::Report(it) => it.branch.iter_mut().collect(),
            Self::AddAttachment(it) => {
                let mut texts = vec![&mut it.text];
                texts.extend(&mut it.change);
                texts
            }
            _ => vec![],
        }
    }
}

fn texts_of(values: &mut ChangeValues) -> Vec<&mut String> {
    let mut texts: Vec<_> = values.custom_sensitive_areas.iter_mut().collect();
    let calls = values.judgement_calls.iter_mut();
    texts.extend(calls.flat_map(|call| [&mut call.chosen, &mut call.rejected]));
    texts
}
