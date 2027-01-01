use std::io::{self, Write};

use anyhow::{Context, Error, Result};
use brig_proto::worker::next_task_response::Answer;
use brig_proto::worker::{ConfirmStartRequest, HeldTask, HelloRequest, NextTaskRequest, SentBack};

use crate::changes::{print_changes, print_dropped_changes};
use crate::client::{Coordinator, NoLongerHeld, still_held};
use crate::opened::{print_approval, print_dropped_approval};
use crate::sandbox::Sandbox;
use crate::tasks::{
    print_accepted_next, print_dependencies, print_description, print_fields, print_stage,
};
use crate::verdict::print_waiting;
use crate::waiting::{say_resumed, say_stuck};

const LONGEST_REASON: usize = 2_000;

pub async fn run() -> Result<()> {
    let coordinator = Coordinator::from_environment()?;
    let sandbox = Sandbox::from_environment()?;
    let worker = coordinator
        .call(async |client| client.hello(HelloRequest {}).await)
        .await?;
    let alone = sandbox.wait_to_be_alone()?;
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
            let reset = match worker.repository_name {
                Some(_) => sandbox.reset_with_a_clone(&alone),
                None => sandbox.reset_without_a_clone(),
            };
            let start = match reset {
                Ok(start) => start,
                Err(failure) => {
                    return Err(say_that_it_failed(&coordinator, task_id, failure).await);
                }
            };
            if held.is_stuck {
                say_resumed(&coordinator, task_id).await?;
                held.is_stuck = false;
            }
            let confirmed = coordinator
                .call(async |client| client.confirm_start(ConfirmStartRequest { task_id }).await)
                .await?;
            still_held(confirmed.no_longer_held)?;
            print(held, &format!("Newly claimed: {start}"))
        }
        Answer::Resumed(held) => print(held, "Resumed: this Worker held the Task already"),
    }
}

async fn say_that_it_failed(coordinator: &Coordinator, task_id: i64, failure: Error) -> Error {
    let reason = reason_of_a_failed_reset(&failure);
    match say_stuck(coordinator, task_id, &reason).await {
        Ok(()) => failure.context(format!(
            "the reset failed, so Task {task_id} was not started and is marked stuck"
        )),
        Err(untold) if untold.is::<NoLongerHeld>() => untold,
        Err(untold) => failure.context(format!(
            "could not say that this Worker is stuck: {untold:#}\n\
             the reset failed, so Task {task_id} was not started"
        )),
    }
}

fn reason_of_a_failed_reset(failure: &Error) -> String {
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
    let stage = held.stage.map(|_| held.stage());
    let accepted_next: Vec<_> = held.accepted_next().collect();
    let task = held.task.unwrap_or_default();
    let mut stdout = io::stdout().lock();
    writeln!(stdout, "accepted")?;
    writeln!(stdout, "{how}")?;
    let summary = task.summary.unwrap_or_default();
    print_fields(&mut stdout, &summary)?;
    match stage {
        Some(stage) => print_stage(
            &mut stdout,
            stage,
            held.stage_change.as_deref(),
            held.stage_round,
        )?,
        None => print_waiting(&mut stdout, summary.id)?,
    }
    if let Some(sent_back) = held.sent_back {
        print_sent_back(&mut stdout, sent_back)?;
    }
    if let Some(approval) = &held.approval {
        print_approval(&mut stdout, approval)?;
    }
    if held.was_approval_dropped {
        print_dropped_approval(&mut stdout)?;
    }
    if held.is_stuck {
        writeln!(
            stdout,
            "Stuck: until `brig-worker resume` or the next accepted Move"
        )?;
    }
    print_accepted_next(&mut stdout, &accepted_next)?;
    print_changes(&mut stdout, &held.changes)?;
    print_dropped_changes(&mut stdout, &held.dropped_changes)?;
    print_dependencies(&mut stdout, &held.dependencies)?;
    print_description(&mut stdout, task.description.as_deref())
}

fn print_sent_back(out: &mut impl Write, sent_back: SentBack) -> io::Result<()> {
    let feedback = sent_back.feedback_attachment_id;
    if sent_back.is_taken_up {
        writeln!(
            out,
            "Sent back before: the feedback is Attachment {feedback}, and only a Verdict of \
             review-first is accepted"
        )
    } else {
        writeln!(
            out,
            "Sent back by the Operator: `brig-worker attachment {feedback}` prints the feedback, \
             which says what to revise. The next Verdict has to be review-first again"
        )
    }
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
