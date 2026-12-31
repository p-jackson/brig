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
    #[serde(skip_serializing_if = "Option::is_none")]
    pub worker: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub change: Option<String>,
}

impl From<host::Attachment> for Attachment {
    fn from(attachment: host::Attachment) -> Self {
        let label = AttachmentLabel::from_wire(attachment.label());
        Self {
            id: attachment.id,
            label: label.map_or(UNKNOWN, AttachmentLabel::as_str),
            worker: attachment.worker,
            change: attachment.change,
        }
    }
}

#[derive(Serialize)]
struct Report {
    id: i64,
    task_id: i64,
    label: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    change: Option<String>,
    content: Content,
}

#[derive(Serialize)]
#[serde(untagged)]
enum Content {
    OfTheHostSide(String),
    OfAWorker(WorkersText),
}

#[derive(Serialize)]
pub struct WorkersText {
    pub worker: String,
    pub text: String,
}

pub fn new_mark() -> Result<Mark> {
    let mut bits = [0; 16];
    getrandom::fill(&mut bits).context("could not mark the text as a Worker's")?;
    Ok(Mark::from_random_bits(bits))
}

pub fn show(paths: &Paths, id: i64, json: bool) -> Result<()> {
    let request = GetAttachmentRequest { id };
    let answer = call(paths, async |client| client.get_attachment(request).await)?;
    let attachment = answer
        .attachment
        .context("the Coordinator's answer does not say who wrote the text")?;
    let task_id = attachment.task_id;
    let Attachment {
        id,
        label,
        worker,
        change,
    } = attachment.into();
    let text = answer.text;
    let content = match worker {
        None => Content::OfTheHostSide(text),
        Some(worker) => Content::OfAWorker(WorkersText { worker, text }),
    };
    if json {
        return print_json(&Report {
            id,
            task_id,
            label,
            change,
            content,
        });
    }
    let mut stdout = io::stdout().lock();
    write!(stdout, "Attachment {id}: {label} on Task {task_id}")?;
    if let Some(change) = change {
        write!(stdout, ", Change {change}")?;
    }
    match content {
        Content::OfTheHostSide(text) => {
            writeln!(stdout, ", by the host side\n\n{}", text.trim_end())?;
        }
        Content::OfAWorker(WorkersText { worker, text }) => {
            write!(stdout, "\n{}", new_mark()?.around(&worker, &text))?;
        }
    }
    Ok(())
}
