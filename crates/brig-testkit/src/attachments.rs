use std::fs;

use anyhow::Result;
use brig_coordinator::{Clock, Coordinator, Door, Paths};
use brig_domain::NewGuidance;
use brig_proto::host::{AddGuidanceRequest, NewTask, TaskKind};
use brig_proto::worker::AttachmentLabel;
use serde_json::json;

use crate::scenario::{add_task, build_while_it_runs, live_worker};
use crate::worker::CallingWorker;

const MOST_BYTES: u32 = 1_024;
const WORKER: &str = "ada";
const PLAN: &str = "\
- Compare **three schedules** against a week of failures
- Measure how long each keeps a customer waiting
- Recommend one, with the numbers behind it

## What counts as failed

An endpoint that answers with a `5xx` status, or not at all within ten seconds. A `4xx` answer is \
the customer's own mistake, and is *not* sent again.

1. Replay the failures of last week
2. Count the attempts each schedule needs
3. Write up what was found

> The log of last week has a gap on Tuesday, between 02:00 and 04:00.
";
const GUIDANCE: &str = "\
- Leave out the queue the vendor has shut down
- Eight attempts are enough
";
const ELSEWHERE: &str = "- Only about the invoices\n";

pub fn attachments(paths: &Paths) -> Result<()> {
    build_while_it_runs(paths, Clock::system(), async |coordinator| {
        coordinator
            .create_project(&"web".parse()?, Door::Socket)
            .await?;
        let task = add(coordinator, "Choose how webhooks are sent again").await?;
        let other = add(coordinator, "Look into the invoices").await?;
        let worker = live_worker(coordinator, WORKER, None).await?;
        let mut ada = CallingWorker::connect(&worker).await?;
        ada.takes_a_task().await?;
        ada.writes(task, AttachmentLabel::Plan, PLAN).await?;
        guide(coordinator, task, GUIDANCE).await?;
        guide(coordinator, other, ELSEWHERE).await?;
        let access = json!({
            "BRIG_COORDINATOR_URL": format!("http://127.0.0.1:{}", worker.port),
            "BRIG_WORKER_TOKEN": worker.token,
            "SANDBOX_NAME": worker.name,
        });
        let file = paths.config_file().with_file_name("worker.json");
        fs::write(file, access.to_string())?;
        Ok(())
    })
}

async fn add(coordinator: &Coordinator, title: &str) -> Result<i64> {
    let task = NewTask {
        project: "web".into(),
        kind: TaskKind::Report.into(),
        title: title.into(),
        description: Some(format!("- {title}")),
        ..Default::default()
    };
    add_task(coordinator, task).await
}

async fn guide(coordinator: &Coordinator, id: i64, text: &str) -> Result<()> {
    let text = text.into();
    let guidance = NewGuidance::checked(AddGuidanceRequest { id, text }, MOST_BYTES)?;
    coordinator.add_guidance(&guidance, Door::Socket).await?;
    Ok(())
}
