use std::io::{self, Write};

use anyhow::Result;
use brig_coordinator::Paths;
use brig_domain::{Cause, Recommendation};
use brig_proto::Mark;
use brig_proto::host::{self, GetAttachmentRequest};
use serde::Serialize;

use crate::attachment::WorkersText;
use crate::client::call;
use crate::task::UNKNOWN;

#[derive(Serialize)]
pub struct Verdict {
    id: i64,
    worker: String,
    recommendation: &'static str,
    causes: Vec<CauseOfChange>,
    changes: Vec<ChangeInVerdict>,
    reasons_attachment_id: i64,
    reasons: WorkersText,
    #[serde(skip_serializing_if = "Option::is_none")]
    feedback_attachment_id: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    approval_dropped_at_ms: Option<i64>,
}

#[derive(Serialize)]
struct CauseOfChange {
    #[serde(skip_serializing_if = "Option::is_none")]
    change: Option<String>,
    cause: &'static str,
    is_found_by_coordinator: bool,
}

#[derive(Serialize)]
struct ChangeInVerdict {
    change: String,
    commit: Option<String>,
    should_be_read: bool,
    files: Vec<WorkersText>,
}

pub fn with_its_reasons(paths: &Paths, verdict: host::Verdict) -> Result<Verdict> {
    let id = verdict.reasons_attachment_id;
    let request = GetAttachmentRequest { id };
    let reasons = call(paths, async |client| client.get_attachment(request).await)?;
    let recommendation = Recommendation::from_wire(verdict.recommendation());
    let text = |text| WorkersText {
        worker: verdict.worker.clone(),
        text,
    };
    let changes = verdict.changes.into_iter();
    Ok(Verdict {
        recommendation: recommendation.map_or(UNKNOWN, Recommendation::as_str),
        causes: verdict.causes.iter().flat_map(told_one_by_one).collect(),
        changes: changes
            .map(|said| ChangeInVerdict {
                change: said.change,
                commit: said.commit,
                should_be_read: said.should_be_read,
                files: said.files.into_iter().map(text).collect(),
            })
            .collect(),
        id: verdict.id,
        feedback_attachment_id: verdict.feedback_attachment_id,
        approval_dropped_at_ms: verdict.approval_dropped_at_ms,
        reasons_attachment_id: id,
        reasons: text(reasons.text),
        worker: verdict.worker.clone(),
    })
}

fn told_one_by_one(causes: &host::CausesOfChange) -> impl Iterator<Item = CauseOfChange> {
    let said = causes.said_by_worker().map(|cause| (cause, false));
    let found = causes.found_by_coordinator().map(|cause| (cause, true));
    said.chain(found)
        .map(|(cause, is_found_by_coordinator)| CauseOfChange {
            change: causes.change.clone(),
            cause: Cause::from_wire(cause).map_or(UNKNOWN, Cause::as_str),
            is_found_by_coordinator,
        })
}

pub fn print_verdict(out: &mut impl Write, mark: &Mark, verdict: &Verdict) -> io::Result<()> {
    let Verdict {
        id,
        worker,
        recommendation,
        ..
    } = verdict;
    writeln!(out, "Verdict {id}: {recommendation}, by {worker}")?;
    for cause in &verdict.causes {
        let by = if cause.is_found_by_coordinator {
            "found by the Coordinator"
        } else {
            "said by the Worker"
        };
        let about = cause.change.as_ref();
        let about = about.map_or("the whole Task".into(), |key| format!("Change {key}"));
        writeln!(out, "  Cause: {}, {about}, {by}", cause.cause)?;
    }
    for change in &verdict.changes {
        writeln!(out, "  {}", change.change)?;
        let commit = change.commit.as_deref().unwrap_or("none, it is not built");
        writeln!(out, "    Commit: {commit}")?;
        let read = match (change.should_be_read, change.files.len()) {
            (false, _) => "no",
            (true, 0) => "yes, all of it",
            (true, _) => "yes, these files",
        };
        writeln!(out, "    To read: {read}")?;
        if !change.files.is_empty() {
            let files = change.files.iter().map(|file| file.text.as_str());
            let files: Vec<_> = files.collect();
            write!(out, "{}", mark.around(worker, &files.join("\n")))?;
        }
    }
    writeln!(
        out,
        "  Reasons: Attachment {}",
        verdict.reasons_attachment_id
    )?;
    write!(out, "{}", mark.around(worker, &verdict.reasons.text))?;
    if let Some(feedback) = verdict.feedback_attachment_id {
        writeln!(
            out,
            "  Sent back with the feedback in Attachment {feedback}"
        )?;
    }
    if verdict.approval_dropped_at_ms.is_some() {
        writeln!(
            out,
            "  Approved, and then dropped by a later Move of its Worker: the approval allows \
             nothing any more"
        )?;
    }
    Ok(())
}
