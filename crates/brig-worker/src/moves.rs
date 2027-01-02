use std::io::{self, Write};
use std::path::Path;

use anyhow::Result;
use brig_proto::worker::{
    ChecksRequest, ChecksResult, ImplementRequest, PlanRequest, ReportRequest, ReportResponse,
    ReviewResult, Reviewer, ReviewerResult, SelfReviewRequest, WatchedPathMatch,
};
use clap::ValueEnum;
use serde::Deserialize;

use crate::changes::{print_planned_areas, read_plan, read_toml};
use crate::client::{CallError, Client, Coordinator, still_held};
use crate::clone::head_of;
use crate::opened::print_complete;
use crate::sandbox::clone_directory;
use crate::tasks::{print_accepted_next, print_stage};

pub const IMPLEMENT_HELP: &str = "\
Commit the Change first: the Coordinator fetches the commit from this Sandbox during the call, \
which can take over a minute. Give each Change a commit range of its own, from the head of the \
Change below to its own head. When a Change moves, the ones above it need another implement Move on \
its new head. So does a Change that another plan put somewhere else in the order.

Once the Verdict is to open, or the Operator has approved it, this drops the Verdict and the approval: \
the new commits are ones that nobody approved. Make it then only when the pull requests cannot be \
opened without new commits. After a dropped approval the next Verdict has to be review-first.

The answer names the Watched Paths that match a file of that range. One match is enough for the \
Operator to review the Task before its pull requests are opened.";

pub const CHECKS_HELP: &str = "\
Run the repository's own checks as its instructions for agents describe, on the head that the last \
implement Move named. When those name none, run what its CI runs. The result is `none` when there is \
nothing to run, which counts as passed.

Each checks Move on a Change is a round, and the answer gives its number. After a round that failed, \
fix the Change, make another implement Move and then another checks Move.";

pub const SELF_REVIEW_HELP: &str = "\
The file is TOML and holds a table for each reviewer that the Change needs:

  [[review]]
  reviewer = \"code\"         code, security or interface, none of them twice
  result = \"pass\"           pass or changes, or could-not-run for the interface review
  attachment = 7            the id of an Attachment labelled self-review with what this reviewer
                            found; reviewers who wrote the same text share one

  code       every Change needs it
  security   needed when the Risk Level is medium or high, a Sensitive Area is declared or a Watched
             Path matched
  interface  needed when the Change touches the interface, and `could-not-run` counts as a pass

All of them go in one Move, once the checks of the Change have passed on its head. A review counts \
for as long as the Change's own diff stays the same, until `brig-worker declare` raises the Risk \
Level, adds a Sensitive Area or marks the interface.";

#[derive(Clone, Copy, ValueEnum)]
pub enum Checked {
    Pass,
    Fail,
    None,
}

impl From<Checked> for ChecksResult {
    fn from(checked: Checked) -> Self {
        match checked {
            Checked::Pass => Self::Pass,
            Checked::Fail => Self::Fail,
            Checked::None => Self::NoneFound,
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SelfReview {
    review: Vec<Entry>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Entry {
    reviewer: By,
    result: Said,
    attachment: i64,
}

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "kebab-case")]
enum By {
    Code,
    Security,
    Interface,
}

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "kebab-case")]
enum Said {
    Pass,
    Changes,
    CouldNotRun,
}

impl From<Entry> for ReviewerResult {
    fn from(entry: Entry) -> Self {
        let reviewer = match entry.reviewer {
            By::Code => Reviewer::Code,
            By::Security => Reviewer::Security,
            By::Interface => Reviewer::Interface,
        };
        let result = match entry.result {
            Said::Pass => ReviewResult::Pass,
            Said::Changes => ReviewResult::Changes,
            Said::CouldNotRun => ReviewResult::CouldNotRun,
        };
        Self {
            reviewer: reviewer.into(),
            result: result.into(),
            attachment_id: entry.attachment,
        }
    }
}

pub async fn plan(task_id: i64, plan_attachment_id: i64, file: Option<&Path>) -> Result<()> {
    let request = PlanRequest {
        task_id,
        plan_attachment_id,
        changes: file.map(read_plan).transpose()?.unwrap_or_default(),
    };
    let answer = Coordinator::from_environment()?
        .call(async |client| client.plan(request.clone()).await)
        .await?;
    let accepted_next: Vec<_> = answer.accepted_next().collect();
    let stage = answer.stage();
    still_held(answer.no_longer_held)?;
    let mut stdout = io::stdout().lock();
    writeln!(stdout, "accepted")?;
    let (change, round) = (answer.stage_change.as_deref(), answer.stage_round);
    print_stage(&mut stdout, stage, change, round)?;
    print_planned_areas(&mut stdout, &request.changes)?;
    print_accepted_next(&mut stdout, &accepted_next)?;
    Ok(())
}

pub async fn implement(
    task_id: i64,
    change: &str,
    base: Option<&str>,
    head: Option<&str>,
    evidence_attachment_id: i64,
) -> Result<()> {
    let coordinator = Coordinator::from_environment()?;
    let request = ImplementRequest {
        task_id,
        change: change.into(),
        base: base.map(Into::into),
        head: or_head(head)?,
        evidence_attachment_id,
    };
    let answer = coordinator
        .call_that_fetches(async |client| client.implement(request.clone()).await)
        .await?;
    let accepted_next: Vec<_> = answer.accepted_next().collect();
    let (stage, round) = (answer.stage(), answer.stage_round);
    still_held(answer.no_longer_held)?;
    let mut stdout = io::stdout().lock();
    writeln!(stdout, "accepted")?;
    print_stage(&mut stdout, stage, answer.stage_change.as_deref(), round)?;
    writeln!(
        stdout,
        "Change {change}: {} to {}",
        answer.base, request.head
    )?;
    print_watched_paths(&mut stdout, &answer.watched_paths, answer.matches)?;
    print_accepted_next(&mut stdout, &accepted_next)?;
    Ok(())
}

fn or_head(commit: Option<&str>) -> Result<String> {
    commit.map_or_else(|| head_of(&clone_directory()?), |commit| Ok(commit.into()))
}

pub async fn checks(
    task_id: i64,
    change: &str,
    commit: Option<&str>,
    result: Checked,
    checks_attachment_id: i64,
) -> Result<()> {
    let coordinator = Coordinator::from_environment()?;
    let request = ChecksRequest {
        task_id,
        change: change.into(),
        commit: or_head(commit)?,
        result: ChecksResult::from(result).into(),
        checks_attachment_id,
    };
    let answer = coordinator
        .call(async |client| client.checks(request.clone()).await)
        .await?;
    let accepted_next: Vec<_> = answer.accepted_next().collect();
    let (stage, round) = (answer.stage(), answer.stage_round);
    still_held(answer.no_longer_held)?;
    let mut stdout = io::stdout().lock();
    writeln!(stdout, "accepted")?;
    print_stage(&mut stdout, stage, answer.stage_change.as_deref(), round)?;
    writeln!(stdout, "Round: {} of Change {change}", answer.round)?;
    print_accepted_next(&mut stdout, &accepted_next)?;
    Ok(())
}

pub async fn self_review(task_id: i64, change: &str, file: &Path) -> Result<()> {
    let SelfReview { review } = read_toml(file)?;
    let request = SelfReviewRequest {
        task_id,
        change: change.into(),
        results: review.into_iter().map(Into::into).collect(),
    };
    let answer = Coordinator::from_environment()?
        .call(async |client| client.self_review(request.clone()).await)
        .await?;
    let accepted_next: Vec<_> = answer.accepted_next().collect();
    let (stage, round) = (answer.stage(), answer.stage_round);
    still_held(answer.no_longer_held)?;
    let mut stdout = io::stdout().lock();
    writeln!(stdout, "accepted")?;
    print_stage(&mut stdout, stage, answer.stage_change.as_deref(), round)?;
    print_accepted_next(&mut stdout, &accepted_next)?;
    Ok(())
}

fn print_watched_paths(
    out: &mut impl Write,
    paths: &[WatchedPathMatch],
    matches: u64,
) -> io::Result<()> {
    if paths.is_empty() {
        return writeln!(out, "Watched Paths: none matched");
    }
    writeln!(out, "Watched Paths:")?;
    for path in paths {
        writeln!(out, "  {}  {}", path.pattern, path.label)?;
        for file in &path.files {
            writeln!(out, "    {file}")?;
        }
    }
    let named: usize = paths.iter().map(|path| path.files.len()).sum();
    if u64::try_from(named).is_ok_and(|named| named < matches) {
        writeln!(out, "  {named} of {matches} matches are listed")?;
    }
    Ok(())
}

pub async fn hand_in(
    coordinator: &Coordinator,
    request: &ReportRequest,
) -> Result<ReportResponse, CallError> {
    let make = async |client: &mut Client| client.report(request.clone()).await;
    if request.commit.is_some() {
        coordinator.call_that_fetches(make).await
    } else {
        coordinator.call(make).await
    }
}

pub async fn report(
    task_id: i64,
    report_attachment_id: i64,
    commit: Option<&str>,
    branch: Option<&str>,
) -> Result<()> {
    let request = ReportRequest {
        task_id,
        report_attachment_id,
        commit: commit.map(Into::into),
        branch: branch.map(Into::into),
    };
    let answer = hand_in(&Coordinator::from_environment()?, &request).await?;
    still_held(answer.no_longer_held)?;
    let mut stdout = io::stdout().lock();
    writeln!(stdout, "accepted")?;
    print_complete(&mut stdout, task_id)?;
    Ok(())
}
