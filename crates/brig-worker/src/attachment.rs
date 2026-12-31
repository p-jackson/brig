use std::fs;
use std::io::{self, Write};
use std::path::Path;

use anyhow::{Context, Result};
use brig_proto::Mark;
use brig_proto::worker::{AddAttachmentRequest, AttachmentLabel, GetAttachmentRequest};
use clap::ValueEnum;

use crate::client::{Coordinator, UsageError, still_held};
use crate::tasks::label_in_words;

#[derive(Clone, Copy, ValueEnum)]
pub enum Label {
    Plan,
    Report,
    FollowUp,
    Evidence,
    Checks,
    SelfReview,
    VerdictReasons,
}

impl From<Label> for AttachmentLabel {
    fn from(label: Label) -> Self {
        match label {
            Label::Plan => Self::Plan,
            Label::Report => Self::Report,
            Label::FollowUp => Self::FollowUp,
            Label::Evidence => Self::Evidence,
            Label::Checks => Self::Checks,
            Label::SelfReview => Self::SelfReview,
            Label::VerdictReasons => Self::VerdictReasons,
        }
    }
}

pub async fn add(task_id: i64, label: Label, change: Option<&str>, file: &Path) -> Result<()> {
    let text = fs::read_to_string(file).map_err(|source| UsageError::NotReadable {
        path: file.to_owned(),
        source,
    })?;
    let request = AddAttachmentRequest {
        task_id,
        label: AttachmentLabel::from(label).into(),
        text,
        change: change.map(Into::into),
    };
    let answer = Coordinator::from_environment()?
        .upload(async |client| client.add_attachment(request.clone()).await)
        .await?;
    still_held(answer.no_longer_held)?;
    let mut stdout = io::stdout().lock();
    writeln!(stdout, "accepted")?;
    writeln!(stdout, "Attachment: {}", answer.attachment_id)?;
    Ok(())
}

pub async fn show(attachment_id: i64) -> Result<()> {
    let answer = Coordinator::from_environment()?
        .call(async |client| {
            let request = GetAttachmentRequest { attachment_id };
            client.get_attachment(request).await
        })
        .await?;
    let attachment = answer
        .attachment
        .context("the Coordinator's answer does not say who wrote the text")?;
    let label = label_in_words(attachment.label());
    let (id, task) = (attachment.id, attachment.task_id);
    let mut stdout = io::stdout().lock();
    writeln!(stdout, "accepted")?;
    write!(stdout, "Attachment {id}: {label} on Task {task}")?;
    if let Some(change) = &attachment.change {
        write!(stdout, ", Change {change}")?;
    }
    if let Some(worker) = &attachment.worker {
        let mut bits = [0; 16];
        getrandom::fill(&mut bits).context("could not mark the text as a Worker's")?;
        let text = Mark::from_random_bits(bits).around(worker, &answer.text);
        write!(stdout, "\n{text}")?;
    } else {
        let text = answer.text.trim_end();
        writeln!(stdout, ", by the host side\n\n{text}")?;
    }
    Ok(())
}
