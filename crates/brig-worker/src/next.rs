use std::io::{self, Write};

use anyhow::{Context, Result, bail};
use brig_proto::worker::next_task_response::Answer;
use brig_proto::worker::{ConfirmStartRequest, HeldTask, HelloRequest, NextTaskRequest};

use crate::client::{Coordinator, NoLongerHeld, still_held};
use crate::sandbox::Sandbox;
use crate::tasks::{
    print_accepted_next, print_dependencies, print_description, print_fields, stage_in_words,
};
use crate::waiting::{say_resumed, say_stuck};

const LONGEST_REASON: usize = 2_000;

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
    let _alone = sandbox.wait_to_be_alone()?;
    let next = coordinator
        .call(async |client| client.next_task(NextTaskRequest {}).await)
        .await?;
    let answer = next.answer.context("the Coordinator's answer is empty")?;
    sandbox.forget_the_lost_task()?;
    match answer {
        Answer::None(_) => {
            let mut stdout = io::stdout().lock();
            writeln!(stdout, "accepted")?;
            writeln!(stdout, "There is no Task for this Worker now")?;
            Ok(())
        }
        Answer::NewlyClaimed(mut held) => {
            let task_id = id(&held)?;
            if let Err(failure) = sandbox.reset_without_a_clone() {
                let reason = reason_of_a_failed_reset(&failure);
                return Err(match say_stuck(&coordinator, task_id, &reason).await {
                    Ok(()) => failure.context(format!(
                        "the reset failed, so Task {task_id} was not started and is marked stuck"
                    )),
                    Err(untold) if untold.is::<NoLongerHeld>() => untold,
                    Err(untold) => failure.context(format!(
                        "could not say that this Worker is stuck: {untold:#}\n\
                         the reset failed, so Task {task_id} was not started"
                    )),
                });
            }
            if held.is_stuck {
                say_resumed(&coordinator, task_id).await?;
                held.is_stuck = false;
            }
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

fn reason_of_a_failed_reset(failure: &anyhow::Error) -> String {
    let mut reason = format!("The reset before the Task failed: {failure:#}")
        .replace(|character: char| character.is_control(), " ");
    reason.truncate(reason.floor_char_boundary(LONGEST_REASON));
    reason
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
    if held.is_stuck {
        writeln!(
            stdout,
            "Stuck: until `brig-worker resume` or the next accepted Move"
        )?;
    }
    print_accepted_next(&mut stdout, &accepted_next)?;
    print_dependencies(&mut stdout, &held.dependencies)?;
    print_description(&mut stdout, task.description.as_deref())
}

#[cfg(test)]
mod tests {
    use anyhow::anyhow;

    use super::*;

    #[test]
    fn the_reason_of_a_failed_reset_is_one_the_coordinator_takes() {
        let failure = anyhow!("Permission denied").context("could not delete a\r\u{1b}[2Jb");
        assert_eq!(
            reason_of_a_failed_reset(&failure),
            "The reset before the Task failed: could not delete a  [2Jb: Permission denied"
        );
        let reason = reason_of_a_failed_reset(&anyhow!("{}", "é".repeat(2_000)));
        assert!((LONGEST_REASON - 1..=LONGEST_REASON).contains(&reason.len()));
    }
}
