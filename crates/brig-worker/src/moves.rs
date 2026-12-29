use std::io::{self, Write};

use anyhow::Result;
use brig_proto::worker::{PlanRequest, ReportRequest};

use crate::client::{Coordinator, still_held};
use crate::tasks::{print_accepted_next, stage_in_words};

pub async fn plan(task_id: i64, plan_attachment_id: i64) -> Result<()> {
    let request = PlanRequest {
        task_id,
        plan_attachment_id,
    };
    let answer = Coordinator::from_environment()?
        .call(async |client| client.plan(request).await)
        .await?;
    let accepted_next: Vec<_> = answer.accepted_next().collect();
    let stage = stage_in_words(answer.stage());
    still_held(answer.no_longer_held)?;
    let mut stdout = io::stdout().lock();
    writeln!(stdout, "accepted")?;
    writeln!(stdout, "Stage: {stage}")?;
    print_accepted_next(&mut stdout, &accepted_next)?;
    Ok(())
}

pub async fn report(task_id: i64, report_attachment_id: i64, commit: Option<&str>) -> Result<()> {
    let request = ReportRequest {
        task_id,
        report_attachment_id,
        commit: commit.map(Into::into),
    };
    let answer = Coordinator::from_environment()?
        .call(async |client| client.report(request.clone()).await)
        .await?;
    still_held(answer.no_longer_held)?;
    let mut stdout = io::stdout().lock();
    writeln!(stdout, "accepted")?;
    writeln!(
        stdout,
        "Task {task_id} is complete: `brig-worker next` asks for another"
    )?;
    Ok(())
}
