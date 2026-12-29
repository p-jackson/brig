use std::io::{self, Write};

use anyhow::{Context, Result};
use brig_coordinator::Paths;
use brig_domain::AttachmentLabel;
use brig_proto::Mark;
use brig_proto::host::{self, GetAttachmentRequest};
use serde::Serialize;

use crate::client::call;
use crate::output::print_json;
use crate::task::UNKNOWN;

#[derive(Serialize)]
pub struct Attachment {
    pub id: i64,
    pub label: &'static str,
    pub worker: String,
}

impl From<host::Attachment> for Attachment {
    fn from(attachment: host::Attachment) -> Self {
        let label = AttachmentLabel::from_wire(attachment.label());
        Self {
            id: attachment.id,
            label: label.map_or(UNKNOWN, AttachmentLabel::as_str),
            worker: attachment.worker,
        }
    }
}

#[derive(Serialize)]
struct Report {
    id: i64,
    task_id: i64,
    label: &'static str,
    content: WorkersText,
}

#[derive(Serialize)]
struct WorkersText {
    worker: String,
    text: String,
}

pub fn show(paths: &Paths, id: i64, json: bool) -> Result<()> {
    let request = GetAttachmentRequest { id };
    let answer = call(paths, async |client| client.get_attachment(request).await)?;
    let attachment = answer.attachment.unwrap_or_default();
    let task_id = attachment.task_id;
    let Attachment { id, label, worker } = attachment.into();
    let text = answer.text;
    if json {
        return print_json(&Report {
            id,
            task_id,
            label,
            content: WorkersText { worker, text },
        });
    }
    let mut bits = [0; 16];
    getrandom::fill(&mut bits).context("could not mark the text as a Worker's")?;
    let text = Mark::from_random_bits(bits).around(&worker, &text);
    let mut stdout = io::stdout().lock();
    writeln!(stdout, "Attachment {id}: {label} on Task {task_id}")?;
    write!(stdout, "{text}")?;
    Ok(())
}
