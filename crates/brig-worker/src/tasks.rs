use std::io::{self, Write};

use anyhow::Result;
use brig_proto::worker::{
    AttachmentLabel, Dependency, GetTaskRequest, ListProjectTasksRequest, LostTask, Move, Priority,
    Stage, TaskKind, TaskSummary,
};

use crate::client::{Coordinator, still_held};
use crate::opened::{new_mark, print_pull_requests};

const HEADINGS: [&str; 9] = [
    "ID",
    "STATE",
    "HELD BY",
    "KIND",
    "REPOSITORY",
    "PRIORITY",
    "TICKET",
    "DEPENDS ON",
    "TITLE",
];

pub async fn list() -> Result<()> {
    let answer = Coordinator::from_environment()?
        .call(async |client| {
            let request = ListProjectTasksRequest {};
            client.list_project_tasks(request).await
        })
        .await?;
    let rows: Vec<[String; 9]> = [HEADINGS.map(Into::into)]
        .into_iter()
        .chain(answer.tasks.iter().map(row))
        .collect();
    let widths = rows.iter().fold([0; 9], |mut widths, row| {
        for (width, cell) in widths.iter_mut().zip(row) {
            *width = cell.len().max(*width);
        }
        widths
    });
    let mut stdout = io::stdout().lock();
    writeln!(stdout, "accepted")?;
    for row in rows {
        let cells = row.iter().zip(widths);
        let cells: Vec<String> = cells
            .map(|(cell, width)| format!("{cell:width$}"))
            .collect();
        writeln!(stdout, "{}", cells.join("  ").trim_end())?;
    }
    for TaskSummary {
        id, pull_requests, ..
    } in &answer.tasks
    {
        print_pull_requests(&mut stdout, &format!(" of Task {id}"), pull_requests)?;
    }
    Ok(())
}

pub async fn show(task_id: i64) -> Result<()> {
    let answer = Coordinator::from_environment()?
        .call(async |client| client.get_task(GetTaskRequest { task_id }).await)
        .await?;
    still_held(answer.no_longer_held)?;
    let task = answer.task.unwrap_or_default();
    let summary = task.summary.unwrap_or_default();
    let mut stdout = io::stdout().lock();
    writeln!(stdout, "accepted")?;
    writeln!(
        stdout,
        "Held by this Worker: {}",
        if answer.is_held_by_caller {
            "yes"
        } else {
            "no"
        }
    )?;
    print_fields(&mut stdout, &summary)?;
    writeln!(stdout, "State: {}", state_in_words(&summary))?;
    if let Some(holder) = &summary.holder {
        writeln!(stdout, "Held by: {holder}")?;
    }
    if !summary.depends_on.is_empty() {
        writeln!(stdout, "Depends on: {}", ids(&summary.depends_on))?;
    }
    print_pull_requests(&mut stdout, "", &summary.pull_requests)?;
    if !answer.attachments.is_empty() {
        writeln!(stdout, "Attachments:")?;
    }
    for attachment in &answer.attachments {
        let label = label_in_words(attachment.label());
        let author = attachment.worker.as_deref().unwrap_or("the host side");
        let id = attachment.id;
        match &attachment.change {
            Some(change) => writeln!(stdout, "  {id}  {label}  by {author}, on {change}")?,
            None => writeln!(stdout, "  {id}  {label}  by {author}")?,
        }
    }
    print_description(&mut stdout, task.description.as_deref())
}

pub fn print_fields(out: &mut impl Write, task: &TaskSummary) -> Result<()> {
    writeln!(out, "Task {}: {}", task.id, task.title)?;
    writeln!(out, "Kind: {}", kind_in_words(task.kind()))?;
    if let Some(repository) = &task.repository {
        writeln!(out, "Repository: {repository}")?;
    }
    writeln!(out, "Priority: {}", priority_in_words(task.priority()))?;
    if task.minimum_risk.is_some() {
        let level = words(task.minimum_risk().as_str_name(), "RISK_LEVEL_");
        writeln!(out, "Minimum Risk Level: {level}")?;
    }
    if let Some(ticket) = ticket(task) {
        writeln!(out, "Ticket: {ticket}")?;
    }
    Ok(())
}

pub fn print_dependencies(out: &mut impl Write, dependencies: &[Dependency]) -> Result<()> {
    if !dependencies.is_empty() {
        writeln!(out, "Depends on:")?;
    }
    for Dependency {
        task,
        report,
        report_commit,
        ..
    } in dependencies
    {
        if let Some(task) = task {
            let state = state_in_words(task);
            writeln!(out, "  {}  {state}  {}", task.id, task.title)?;
        }
        if let Some(report) = report {
            let (id, worker) = (report.id, report.worker());
            writeln!(out, "     Report: Attachment {id}, by {worker}")?;
        }
        if let Some(commit) = report_commit {
            writeln!(out, "     Commit: {commit}")?;
        }
    }
    for task in dependencies.iter().filter_map(|each| each.task.as_ref()) {
        let of = format!(" of Task {}", task.id);
        print_pull_requests(out, &of, &task.pull_requests)?;
    }
    for dependency in dependencies {
        let Some((report, branch)) = dependency
            .report
            .as_ref()
            .zip(dependency.report_branch.as_ref())
        else {
            continue;
        };
        writeln!(out, "Prototype branch of Task {}:", report.task_id)?;
        write!(out, "{}", new_mark()?.around(report.worker(), branch))?;
    }
    Ok(())
}

pub fn print_description(out: &mut impl Write, description: Option<&str>) -> Result<()> {
    if let Some(description) = description {
        writeln!(out, "\n{}", description.trim_end())?;
    }
    Ok(())
}

pub fn print_accepted_next(out: &mut impl Write, moves: &[Move]) -> io::Result<()> {
    if moves.is_empty() {
        return Ok(());
    }
    let moves = moves.iter().map(|each| words(each.as_str_name(), "MOVE_"));
    let moves: Vec<String> = moves.collect();
    writeln!(out, "Accepted next: {}", moves.join(", "))
}

pub fn lost_in_words(lost: &LostTask) -> String {
    let end = words(lost.end().as_str_name(), "CLAIM_END_");
    format!("Task {} was {end}: {}", lost.id, lost.title)
}

pub fn print_stage(
    out: &mut impl Write,
    stage: Stage,
    change: Option<&str>,
    round: Option<u32>,
) -> io::Result<()> {
    write!(out, "Stage: {}", stage_in_words(stage))?;
    if let Some(change) = change {
        write!(out, ", Change {change}")?;
    }
    if let Some(round) = round {
        write!(out, ", round {round}")?;
    }
    writeln!(out)
}

pub fn stage_in_words(stage: Stage) -> String {
    words(stage.as_str_name(), "STAGE_")
}

pub fn label_in_words(label: AttachmentLabel) -> String {
    words(label.as_str_name(), "ATTACHMENT_LABEL_")
}

fn row(task: &TaskSummary) -> [String; 9] {
    let or_none = |cell: Option<String>| cell.unwrap_or_else(|| "-".into());
    [
        task.id.to_string(),
        state_in_words(task),
        or_none(task.holder.clone()),
        kind_in_words(task.kind()),
        or_none(task.repository.clone()),
        priority_in_words(task.priority()),
        or_none(ticket(task)),
        or_none((!task.depends_on.is_empty()).then(|| ids(&task.depends_on))),
        task.title.clone(),
    ]
}

fn ticket(task: &TaskSummary) -> Option<String> {
    let ticket = task.ticket.as_ref()?;
    Some(if task.is_part_of_ticket {
        format!("part of {ticket}")
    } else {
        ticket.clone()
    })
}

fn ids(ids: &[i64]) -> String {
    let ids: Vec<String> = ids.iter().map(ToString::to_string).collect();
    ids.join(", ")
}

fn state_in_words(task: &TaskSummary) -> String {
    if task.is_rejected {
        return "rejected".into();
    }
    words(task.state().as_str_name(), "TASK_STATE_")
}

fn kind_in_words(kind: TaskKind) -> String {
    words(kind.as_str_name(), "TASK_KIND_")
}

fn priority_in_words(priority: Priority) -> String {
    words(priority.as_str_name(), "PRIORITY_")
}

pub fn words(name: &str, prefix: &str) -> String {
    let word = name.strip_prefix(prefix).unwrap_or(name);
    word.to_ascii_lowercase().replace('_', "-")
}
