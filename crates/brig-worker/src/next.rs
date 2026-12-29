use std::io::{self, Write};

use anyhow::{Context, Result, bail};
use brig_proto::worker::next_task_response::Answer;
use brig_proto::worker::{ConfirmStartRequest, HeldTask, HelloRequest, NextTaskRequest};

use crate::client::{Coordinator, still_held};
use crate::sandbox::Sandbox;
use crate::tasks::{
    print_accepted_next, print_dependencies, print_description, print_fields, stage_in_words,
};

pub async fn run() -> Result<()> {
    let coordinator = Coordinator::from_environment()?;
    let sandbox = Sandbox::from_environment()?;
    let worker = coordinator
        .call(async |client| client.hello(HelloRequest {}).await)
        .await?;
    if let Some(repository) = worker.repository_name {
        bail!(
            "this Worker is made for the Repository {repository}, and this version of \
             brig-worker cannot reset a clone: no Task was asked for"
        );
    }
    let _alone = sandbox.wait_for_other_starts()?;
    let next = coordinator
        .call(async |client| client.next_task(NextTaskRequest {}).await)
        .await?;
    match next.answer.context("the Coordinator's answer is empty")? {
        Answer::None(_) => {
            let mut stdout = io::stdout().lock();
            writeln!(stdout, "accepted")?;
            writeln!(stdout, "There is no Task for this Worker now")?;
            Ok(())
        }
        Answer::NewlyClaimed(held) => {
            sandbox
                .reset_without_a_clone()
                .context("the reset failed, so the Task was not started")?;
            let task_id = id(&held)?;
            let confirmed = coordinator
                .call(async |client| client.confirm_start(ConfirmStartRequest { task_id }).await)
                .await?;
            still_held(confirmed.no_longer_held)?;
            let directory = sandbox.working_directory();
            print(
                held,
                &format!(
                    "Newly claimed: the reset ran, and {} is empty",
                    directory.display()
                ),
            )
        }
        Answer::Resumed(held) => print(held, "Resumed: this Worker held the Task already"),
    }
}

fn id(held: &HeldTask) -> Result<i64> {
    let summary = held.task.as_ref().and_then(|task| task.summary.as_ref());
    Ok(summary.context("the Coordinator's answer has no Task")?.id)
}

fn print(held: HeldTask, how: &str) -> Result<()> {
    let stage = stage_in_words(held.stage());
    let accepted_next: Vec<_> = held.accepted_next().collect();
    let task = held.task.unwrap_or_default();
    let mut stdout = io::stdout().lock();
    writeln!(stdout, "accepted")?;
    writeln!(stdout, "{how}")?;
    print_fields(&mut stdout, &task.summary.unwrap_or_default())?;
    writeln!(stdout, "Stage: {stage}")?;
    print_accepted_next(&mut stdout, &accepted_next)?;
    print_dependencies(&mut stdout, &held.dependencies)?;
    print_description(&mut stdout, task.description.as_deref())
}
