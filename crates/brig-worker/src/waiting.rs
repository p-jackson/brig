use std::io::{self, Write};
use std::time::Duration;

use anyhow::Result;
use brig_proto::worker::{ResumeRequest, StuckRequest, WaitEnd};

use crate::client::{Coordinator, still_held};
use crate::opened::print_approval;

pub async fn stuck(task_id: i64, reason: &str) -> Result<()> {
    say_stuck(&Coordinator::from_environment()?, task_id, reason).await?;
    let mut stdout = io::stdout().lock();
    writeln!(stdout, "accepted")?;
    writeln!(
        stdout,
        "Task {task_id} is marked stuck: `brig-worker wait --task {task_id}` waits for the Operator"
    )?;
    Ok(())
}

pub async fn resume(task_id: i64) -> Result<()> {
    say_resumed(&Coordinator::from_environment()?, task_id).await?;
    let mut stdout = io::stdout().lock();
    writeln!(stdout, "accepted")?;
    writeln!(stdout, "Task {task_id} is not stuck")?;
    Ok(())
}

pub async fn wait(task_id: i64, hold: Duration) -> Result<()> {
    let answer = Coordinator::from_environment()?.wait(task_id, hold).await?;
    let (end, attachment) = (answer.end(), answer.attachment_id());
    let mut stdout = io::stdout().lock();
    if let Err(lost) = still_held(answer.no_longer_held) {
        writeln!(stdout, "{lost}")?;
        return Ok(());
    }
    writeln!(stdout, "accepted")?;
    match end {
        WaitEnd::NotWaiting => writeln!(stdout, "Task {task_id} is not waiting for anything")?,
        WaitEnd::AttachmentAdded => writeln!(
            stdout,
            "Attachment {attachment} was added to Task {task_id}: \
             `brig-worker attachment {attachment}` prints it"
        )?,
        WaitEnd::SentBack => writeln!(
            stdout,
            "The Operator sent Task {task_id} back: \
             `brig-worker attachment {attachment}` prints the feedback, which says what to revise"
        )?,
        WaitEnd::Approved => {
            writeln!(stdout, "The Operator approved Task {task_id}")?;
            print_approval(&mut stdout, &answer.approval.unwrap_or_default())?;
        }
        WaitEnd::NothingYet | WaitEnd::Unspecified => {
            writeln!(stdout, "Nothing yet: Task {task_id} is still waiting")?;
        }
    }
    Ok(())
}

pub async fn say_stuck(coordinator: &Coordinator, task_id: i64, reason: &str) -> Result<()> {
    let answer = coordinator
        .call(async |client| {
            let reason = reason.into();
            client.stuck(StuckRequest { task_id, reason }).await
        })
        .await?;
    Ok(still_held(answer.no_longer_held)?)
}

pub async fn say_resumed(coordinator: &Coordinator, task_id: i64) -> Result<()> {
    let answer = coordinator
        .call(async |client| client.resume(ResumeRequest { task_id }).await)
        .await?;
    Ok(still_held(answer.no_longer_held)?)
}
