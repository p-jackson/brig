use std::io::{self, Write};
use std::path::Path;

use anyhow::Result;
use brig_proto::worker::{ImplementRequest, PlanRequest, ReportRequest, WatchedPathMatch};

use crate::changes::{print_planned_areas, read_plan};
use crate::client::{Coordinator, still_held};
use crate::clone::head_of;
use crate::sandbox::clone_directory;
use crate::tasks::{print_accepted_next, print_stage};

pub const IMPLEMENT_HELP: &str = "\
Commit the Change first: the Coordinator fetches the commit from this Sandbox during the call, \
which can take over a minute. Give each Change a commit range of its own, from the head of the \
Change below to its own head. When a Change moves, the ones above it need another implement Move on \
its new head.

The answer names the Watched Paths that match a file of that range. One match is enough for the \
Operator to review the Task before its pull requests are opened.";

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
    print_stage(&mut stdout, stage, answer.stage_change.as_deref())?;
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
        head: match head {
            Some(head) => head.into(),
            None => head_of(&clone_directory()?)?,
        },
        evidence_attachment_id,
    };
    let answer = coordinator
        .call_that_fetches(async |client| client.implement(request.clone()).await)
        .await?;
    let accepted_next: Vec<_> = answer.accepted_next().collect();
    let stage = answer.stage();
    still_held(answer.no_longer_held)?;
    let mut stdout = io::stdout().lock();
    writeln!(stdout, "accepted")?;
    print_stage(&mut stdout, stage, answer.stage_change.as_deref())?;
    writeln!(
        stdout,
        "Change {change}: {} to {}",
        answer.base, request.head
    )?;
    print_watched_paths(&mut stdout, &answer.watched_paths, answer.matches)?;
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
