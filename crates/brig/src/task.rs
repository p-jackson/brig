use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::str::FromStr;

use anyhow::{Context, Result};
use brig_coordinator::Paths;
use brig_domain::{NotAWord, Priority, RiskLevel, Stage, TaskKind, TaskState};
use brig_proto::host;
use brig_proto::host::edit_task_request::{
    NewDescription, NewMinimumRisk, NewRepository, NewTicket,
};
use brig_proto::host::{
    AddGuidanceRequest, AddTasksRequest, CancelTaskRequest, EditTaskRequest, GetTaskRequest,
    ListTasksRequest, NewTask, RejectRequest, ReleaseTaskRequest, SendBackRequest,
};
use clap::Args;
use clap::builder::{PossibleValuesParser, TypedValueParser};
use serde::Serialize;

use crate::attachment::{Attachment, WorkersText, new_mark};
use crate::batch;
use crate::changes::{Change, DroppedChange, print_change, print_dropped_changes, risk_in_words};
use crate::client::{call, new_value};
use crate::output::{local_time, print_json, warn};
use crate::pull_requests::{PullRequest, print_pull_requests};
use crate::report::{self, print_report};
use crate::verdict::{Verdict, print_verdict, with_its_reasons};

pub const UNKNOWN: &str = "unknown";
const REJECTED: &str = "rejected";
const LISTENING: &str = "A Session was listening and is told now";

#[derive(Args)]
#[group(skip)]
pub struct Add {
    #[arg(long, value_name = "PATH", conflicts_with = "OneTask")]
    #[arg(help = "Add every Task of a TOML file, or of stdin when it is `-`, or none")]
    file: Option<PathBuf>,
    #[command(flatten)]
    task: Option<OneTask>,
}

#[derive(Args)]
struct OneTask {
    #[arg(
        long,
        value_name = "NAME",
        required = false,
        required_unless_present = "file"
    )]
    #[arg(help = "The Project it belongs to")]
    project: String,
    #[arg(long, required = false, required_unless_present = "file")]
    #[arg(value_parser = one_of::<TaskKind>(TaskKind::WORDS))]
    #[arg(help = "What it is expected to produce")]
    kind: TaskKind,
    #[arg(long, value_name = "NAME")]
    #[arg(help = "The Repository it must be worked in, which a pull request always needs")]
    repo: Option<String>,
    #[arg(
        long,
        value_name = "TEXT",
        required = false,
        required_unless_present = "file"
    )]
    #[arg(help = "One line of at most 200 bytes")]
    title: String,
    #[arg(long, value_name = "TEXT", allow_hyphen_values = true)]
    #[arg(value_parser = parse_description)]
    #[arg(help = "What to do, needed when there is no Ticket")]
    description: Option<String>,
    #[arg(long, value_name = "PATH", conflicts_with = "description")]
    #[arg(help = "Read the description from a file")]
    description_file: Option<PathBuf>,
    #[arg(
        long,
        value_name = "TICKET",
        help = "Its Ticket, as ENG-123 or owner/repo#12"
    )]
    ticket: Option<String>,
    #[arg(long, help = "It is only part of its Ticket")]
    part_of: bool,
    #[arg(long, value_name = "LEVEL", value_parser = one_of::<RiskLevel>(RiskLevel::WORDS))]
    #[arg(help = "The least Risk Level any of its Changes may have")]
    min_risk: Option<RiskLevel>,
    #[arg(long, value_parser = one_of::<Priority>(Priority::WORDS))]
    #[arg(help = "How soon it is handed out: normal when left out")]
    priority: Option<Priority>,
    #[arg(
        long,
        value_name = "ID",
        help = "A Task that has to be complete first; repeatable"
    )]
    depends_on: Vec<i64>,
    #[arg(long, value_name = "ID")]
    #[arg(help = "The Follow-up it comes from, which is marked as dealt with")]
    follow_up: Option<i64>,
}

#[derive(Args)]
#[group(id = "fields", required = true, multiple = true)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "each is a flag of the command, and clap keeps the ones that exclude each other apart"
)]
pub struct Edit {
    #[arg(long, value_name = "NAME")]
    #[arg(help = "The Repository it must be worked in from now on")]
    repo: Option<String>,
    #[arg(long, conflicts_with = "repo")]
    #[arg(help = "It may be worked in any Repository, when it is a report")]
    no_repo: bool,
    #[arg(
        long,
        value_name = "TEXT",
        help = "Its new title: one line of at most 200 bytes"
    )]
    title: Option<String>,
    #[arg(long, value_name = "TEXT", allow_hyphen_values = true)]
    #[arg(value_parser = parse_description, help = "Its new description")]
    description: Option<String>,
    #[arg(long, value_name = "PATH", conflicts_with = "description")]
    #[arg(help = "Read the new description from a file")]
    description_file: Option<PathBuf>,
    #[arg(long, conflicts_with_all = ["description", "description_file"])]
    #[arg(help = "Take its description away, when it has a Ticket")]
    no_description: bool,
    #[arg(
        long,
        value_name = "TICKET",
        help = "Its new Ticket, as ENG-123 or owner/repo#12"
    )]
    ticket: Option<String>,
    #[arg(long, conflicts_with = "ticket")]
    #[arg(help = "Take its Ticket away, when it has a description")]
    no_ticket: bool,
    #[arg(long, help = "It is only part of its Ticket")]
    part_of: bool,
    #[arg(
        long,
        conflicts_with = "part_of",
        help = "It is the whole of its Ticket"
    )]
    no_part_of: bool,
    #[arg(long, value_name = "LEVEL", value_parser = one_of::<RiskLevel>(RiskLevel::WORDS))]
    #[arg(help = "The least Risk Level any of its Changes may have")]
    min_risk: Option<RiskLevel>,
    #[arg(
        long,
        conflicts_with = "min_risk",
        help = "Take its minimum Risk Level away"
    )]
    no_min_risk: bool,
    #[arg(long, value_parser = one_of::<Priority>(Priority::WORDS))]
    #[arg(help = "How soon it is handed out")]
    priority: Option<Priority>,
    #[arg(
        long,
        value_name = "ID",
        help = "One more Task that has to be complete first; repeatable"
    )]
    depends_on: Vec<i64>,
    #[arg(
        long,
        value_name = "ID",
        help = "A Task that no longer has to be complete first; repeatable"
    )]
    no_depends_on: Vec<i64>,
}

#[derive(Args)]
pub struct Filter {
    #[arg(long, value_name = "NAME", help = "Only the Tasks of this Project")]
    project: Option<String>,
    #[arg(long, value_parser = one_of::<TaskState>(TaskState::WORDS))]
    #[arg(help = "Only the Tasks in this state")]
    state: Option<TaskState>,
    #[arg(long)]
    #[arg(
        help = "Also the Tasks that ended more than two weeks ago, or as long as \
                  `fold_ended_after_days` in the configuration says"
    )]
    all: bool,
}

fn parse_description(text: &str) -> Result<String, &'static str> {
    if looks_like_a_flag(text) {
        Err("it looks like a flag: use `--description-file` for text that starts like this")
    } else {
        Ok(text.to_owned())
    }
}

pub fn parse_reason(text: &str) -> Result<String, &'static str> {
    if looks_like_a_flag(text) {
        Err("it looks like a flag: put a space after the hyphen it starts with")
    } else {
        Ok(text.to_owned())
    }
}

pub fn parse_message(text: &str) -> Result<String, &'static str> {
    if looks_like_a_flag(text) {
        Err("it looks like a flag: give text that starts like this on stdin")
    } else {
        Ok(text.to_owned())
    }
}

fn looks_like_a_flag(text: &str) -> bool {
    text.strip_prefix('-')
        .is_some_and(|rest| !rest.starts_with(char::is_whitespace))
}

fn one_of<T>(words: &'static [&'static str]) -> impl TypedValueParser<Value = T>
where
    T: FromStr<Err = NotAWord> + Clone + Send + Sync + 'static,
{
    PossibleValuesParser::new(words).try_map(|word| word.parse())
}

#[derive(Serialize)]
struct AddReport {
    tasks: Vec<Added>,
}

#[derive(Serialize)]
struct Added {
    #[serde(skip_serializing_if = "Option::is_none")]
    key: Option<String>,
    id: i64,
}

#[derive(Serialize)]
struct Report {
    tasks: Vec<Summary>,
}

#[derive(Serialize)]
struct Summary {
    id: i64,
    project: String,
    kind: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    repository: Option<String>,
    title: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    ticket: Option<String>,
    is_part_of_ticket: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    minimum_risk: Option<&'static str>,
    priority: &'static str,
    depends_on: Vec<i64>,
    state: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    is_rejected: Option<bool>,
    cancelled_dependencies: Vec<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    holder: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    stage: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    stage_change: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    stage_round: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    is_holder_silent: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    is_stuck: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    is_sent_back: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    is_approved: Option<bool>,
}

impl Summary {
    fn repository_or_none(&self) -> &str {
        self.repository.as_deref().unwrap_or("-")
    }

    fn standing(&self) -> String {
        let (stuck, silent) = (self.stuck_mark(), self.silent_mark());
        match (&self.holder, self.stage) {
            (Some(holder), None) => format!("{}, held by {holder}{stuck}{silent}", self.state),
            (Some(holder), Some(stage)) => {
                let change = self.stage_change.as_ref();
                let change = change.map_or(String::new(), |key| format!(" {key}"));
                let round = self.stage_round;
                let round = round.map_or(String::new(), |round| format!(" round {round}"));
                format!(
                    "{} by {holder}, {stage}{change}{round}{}{stuck}{silent}",
                    self.state,
                    self.decision_mark()
                )
            }
            (None, _) => self.state_and_why(),
        }
    }

    fn state_and_why(&self) -> String {
        let cancelled = &self.cancelled_dependencies;
        if self.is_rejected == Some(true) {
            return REJECTED.into();
        }
        if self.state != TaskState::Blocked.as_str() || cancelled.is_empty() {
            return self.state.into();
        }
        let tasks = if cancelled.len() == 1 {
            "Task"
        } else {
            "Tasks"
        };
        let ids: Vec<_> = cancelled.iter().map(ToString::to_string).collect();
        format!("{} by cancelled {tasks} {}", self.state, ids.join(", "))
    }

    fn decision_mark(&self) -> &'static str {
        if self.is_sent_back == Some(true) {
            ", sent back"
        } else if self.is_approved == Some(true) {
            ", approved, not yet opened"
        } else {
            ""
        }
    }

    fn stuck_mark(&self) -> &'static str {
        if self.is_stuck == Some(true) {
            ", stuck"
        } else {
            ""
        }
    }

    fn silent_mark(&self) -> &'static str {
        if self.is_holder_silent == Some(true) {
            ", silent"
        } else {
            ""
        }
    }
}

#[derive(Serialize)]
struct Task {
    #[serde(flatten)]
    summary: Summary,
    #[serde(skip_serializing_if = "Option::is_none")]
    cancel_reason: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    description: Option<String>,
    dependencies: Vec<Dependency>,
    #[serde(skip_serializing_if = "Option::is_none")]
    risk_level: Option<&'static str>,
    changes: Vec<Change>,
    dropped_changes: Vec<DroppedChange>,
    #[serde(skip_serializing_if = "Option::is_none")]
    verdict: Option<Verdict>,
    pull_requests: Vec<PullRequest>,
    #[serde(skip_serializing_if = "Option::is_none")]
    report: Option<report::Report>,
    attachments: Vec<Attachment>,
    stuck_reasons: Vec<StuckReason>,
}

#[derive(Serialize)]
struct StuckReason {
    at_ms: i64,
    reason: WorkersText,
}

#[derive(Serialize)]
struct Dependency {
    id: i64,
    title: String,
    state: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    is_rejected: Option<bool>,
}

impl Dependency {
    fn shown_state(&self) -> &'static str {
        if self.is_rejected == Some(true) {
            REJECTED
        } else {
            self.state
        }
    }
}

pub fn read_description(path: &Path) -> Result<String> {
    fs::read_to_string(path)
        .with_context(|| format!("could not read the description {}", path.display()))
}

fn given_description(text: Option<String>, file: Option<PathBuf>) -> Result<Option<String>> {
    match file {
        None => Ok(text),
        Some(path) => read_description(&path).map(Some),
    }
}

impl Edit {
    fn into_request(self, id: i64) -> Result<EditTaskRequest> {
        Ok(EditTaskRequest {
            id,
            title: self.title,
            new_description: new_value(
                given_description(self.description, self.description_file)?,
                NewDescription::Description,
                self.no_description,
                NewDescription::NoDescription,
            ),
            new_ticket: new_value(
                self.ticket,
                NewTicket::Ticket,
                self.no_ticket,
                NewTicket::NoTicket,
            ),
            is_part_of_ticket: (self.part_of || self.no_part_of).then_some(self.part_of),
            new_minimum_risk: new_value(
                self.min_risk,
                |level| NewMinimumRisk::MinimumRisk(host::RiskLevel::from(level).into()),
                self.no_min_risk,
                NewMinimumRisk::NoMinimumRisk,
            ),
            priority: self
                .priority
                .map(|priority| host::Priority::from(priority).into()),
            depends_on: self.depends_on,
            no_longer_depends_on: self.no_depends_on,
            new_repository: new_value(
                self.repo,
                NewRepository::Repository,
                self.no_repo,
                NewRepository::NoRepository,
            ),
        })
    }
}

impl OneTask {
    fn into_new_task(self) -> Result<NewTask> {
        Ok(NewTask {
            project: self.project,
            kind: host::TaskKind::from(self.kind).into(),
            repository: self.repo,
            title: self.title,
            description: given_description(self.description, self.description_file)?,
            ticket: self.ticket,
            is_part_of_ticket: self.part_of,
            minimum_risk: self
                .min_risk
                .map(|level| host::RiskLevel::from(level).into()),
            priority: self
                .priority
                .map(|priority| host::Priority::from(priority).into()),
            depends_on: self.depends_on,
            follow_up: self.follow_up,
            ..Default::default()
        })
    }
}

pub fn add(paths: &Paths, add: Add, json: bool) -> Result<()> {
    let mut tasks = match &add.file {
        Some(file) => batch::read(file)?,
        None => Vec::new(),
    };
    if let Some(task) = add.task {
        tasks.push(task.into_new_task()?);
    }
    let keys: Vec<_> = tasks.iter().map(|task| task.key.clone()).collect();
    let request = AddTasksRequest { tasks };
    let answer = call(paths, async |client| client.add_tasks(request).await)?;
    let tasks: Vec<_> = keys
        .into_iter()
        .zip(answer.ids)
        .map(|(key, id)| Added { key, id })
        .collect();
    if json {
        print_json(&AddReport { tasks })?;
    } else {
        print_added(tasks)?;
    }
    for found in answer.not_in_line {
        let ids: Vec<_> = found.dependency_ids.iter().map(i64::to_string).collect();
        warn(&format!(
            "Task {} depends on the pull-request Tasks {} of the Repository {}, which are not in \
             one line: its Worker cannot start while two of them are unmerged",
            found.task_id,
            ids.join(", "),
            found.repository
        ));
    }
    Ok(())
}

fn print_added(tasks: Vec<Added>) -> Result<()> {
    let key_width = widest(tasks.iter().filter_map(|task| task.key.as_ref()));
    let id_width = widest(tasks.iter().map(|task| task.id.to_string()));
    let mut stdout = io::stdout().lock();
    for Added { key, id } in tasks {
        match key {
            Some(key) => writeln!(stdout, "{key:<key_width$}  {id:>id_width$}")?,
            None => writeln!(stdout, "{id}")?,
        }
    }
    Ok(())
}

pub fn edit(paths: &Paths, id: i64, edit: Edit) -> Result<()> {
    let request = edit.into_request(id)?;
    call(paths, async |client| client.edit_task(request).await)?;
    Ok(())
}

pub fn cancel(paths: &Paths, id: i64, reason: Option<String>) -> Result<()> {
    let request = CancelTaskRequest { id, reason };
    call(paths, async |client| client.cancel_task(request).await)?;
    Ok(())
}

pub fn release(paths: &Paths, id: i64, reason: Option<String>) -> Result<()> {
    let request = ReleaseTaskRequest { id, reason };
    call(paths, async |client| client.release_task(request).await)?;
    Ok(())
}

pub fn guide(paths: &Paths, id: i64, message: Option<String>) -> Result<()> {
    let text = given_message(message)?;
    let request = AddGuidanceRequest { id, text };
    let answer = call(paths, async |client| client.add_guidance(request).await)?;
    writeln!(io::stdout(), "Attachment: {}", answer.attachment_id)?;
    Ok(())
}

fn given_message(message: Option<String>) -> Result<String> {
    match message {
        Some(text) => Ok(text),
        None => io::read_to_string(io::stdin()).context("could not read the text from stdin"),
    }
}

fn current_verdict(paths: &Paths, id: i64) -> Result<i64> {
    let request = GetTaskRequest { id };
    let task = call(paths, async |client| client.get_task(request).await)?;
    Ok(task.verdict.map_or(0, |verdict| verdict.id))
}

pub fn send_back(paths: &Paths, id: i64, message: Option<String>) -> Result<()> {
    let verdict_id = current_verdict(paths, id)?;
    let request = SendBackRequest {
        id,
        verdict_id,
        text: given_message(message)?,
    };
    let answer = call(paths, async |client| client.send_back(request).await)?;
    let worker = answer.worker;
    let mut stdout = io::stdout().lock();
    writeln!(stdout, "Sent back: Verdict {verdict_id}, by {worker}")?;
    writeln!(stdout, "Attachment: {}", answer.attachment_id)?;
    if answer.is_listening {
        writeln!(stdout, "{LISTENING}")?;
    } else {
        writeln!(
            stdout,
            "No Session was listening: one is told when it next waits or asks for work. When none \
             is open, `brig worker open {worker}` starts one"
        )?;
    }
    Ok(())
}

pub fn reject(paths: &Paths, id: i64, reason: Option<String>) -> Result<()> {
    let verdict_id = current_verdict(paths, id)?;
    let request = RejectRequest {
        id,
        verdict_id,
        reason,
    };
    let answer = call(paths, async |client| client.reject(request).await)?;
    let mut stdout = io::stdout().lock();
    writeln!(
        stdout,
        "Rejected: Verdict {verdict_id}, by {}",
        answer.worker
    )?;
    if answer.is_listening {
        writeln!(stdout, "{LISTENING}")?;
    } else {
        writeln!(
            stdout,
            "No Session was listening: the Worker is told at its next call"
        )?;
    }
    Ok(())
}

pub fn list(paths: &Paths, filter: Filter, json: bool) -> Result<()> {
    let request = ListTasksRequest {
        project: filter.project,
        state: filter
            .state
            .map(|state| host::TaskState::from(state).into()),
        leaves_out_folded: !filter.all,
    };
    let answer = call(paths, async |client| client.list_tasks(request).await)?;
    let tasks = answer.tasks.into_iter().map(Summary::from).collect();
    let report = Report { tasks };
    if json {
        return print_json(&report);
    }
    let tasks = report.tasks;
    let id_width = widest(tasks.iter().map(|task| task.id.to_string()));
    let standing_width = widest(tasks.iter().map(Summary::standing));
    let project_width = widest(tasks.iter().map(|task| &task.project));
    let repository_width = widest(tasks.iter().map(Summary::repository_or_none));
    let mut stdout = io::stdout().lock();
    for task in tasks {
        let standing = task.standing();
        let repository = task.repository_or_none();
        let Summary {
            id, project, title, ..
        } = &task;
        writeln!(
            stdout,
            "{id:>id_width$}  {standing:<standing_width$}  {project:<project_width$}  \
             {repository:<repository_width$}  {title}"
        )?;
    }
    Ok(())
}

pub fn show(paths: &Paths, id: i64, json: bool) -> Result<()> {
    let request = GetTaskRequest { id };
    let answer = call(paths, async |client| client.get_task(request).await)?;
    let verdict = answer.verdict.clone();
    let verdict = verdict.map(|verdict| with_its_reasons(paths, verdict));
    let task = Task {
        verdict: verdict.transpose()?,
        risk_level: answer
            .risk_level
            .map(|_| risk_in_words(answer.risk_level())),
        changes: answer.changes.into_iter().map(Into::into).collect(),
        dropped_changes: answer.dropped_changes.into_iter().map(Into::into).collect(),
        summary: answer.summary.unwrap_or_default().into(),
        pull_requests: answer.pull_requests.into_iter().map(Into::into).collect(),
        report: answer.report.map(Into::into),
        cancel_reason: answer.cancel_reason,
        description: answer.description,
        dependencies: answer.dependencies.into_iter().map(Into::into).collect(),
        attachments: answer.attachments.into_iter().map(Into::into).collect(),
        stuck_reasons: answer.stuck_reasons.into_iter().map(Into::into).collect(),
    };
    if json {
        return print_json(&task);
    }
    let summary = task.summary;
    let mut stdout = io::stdout().lock();
    writeln!(stdout, "Task {}: {}", summary.id, summary.title)?;
    let state = summary.state_and_why();
    writeln!(stdout, "State: {state}{}", summary.stuck_mark())?;
    if let Some(reason) = task.cancel_reason {
        writeln!(stdout, "Reason: {}", reason.trim_end())?;
    }
    if let Some(holder) = &summary.holder {
        writeln!(stdout, "Worker: {holder}{}", summary.silent_mark())?;
    }
    if let Some(stage) = summary.stage {
        write!(stdout, "Stage: {stage}")?;
        if let Some(change) = &summary.stage_change {
            write!(stdout, ", Change {change}")?;
        }
        if let Some(round) = summary.stage_round {
            write!(stdout, ", round {round}")?;
        }
        writeln!(stdout, "{}", summary.decision_mark())?;
    }
    writeln!(stdout, "Project: {}", summary.project)?;
    writeln!(stdout, "Kind: {}", summary.kind)?;
    if let Some(repository) = summary.repository {
        writeln!(stdout, "Repository: {repository}")?;
    }
    writeln!(stdout, "Priority: {}", summary.priority)?;
    if let Some(level) = summary.minimum_risk {
        writeln!(stdout, "Minimum Risk Level: {level}")?;
    }
    if let Some(level) = task.risk_level {
        writeln!(stdout, "Risk Level: {level}")?;
    }
    if let Some(ticket) = summary.ticket {
        let part_of = if summary.is_part_of_ticket {
            "part of "
        } else {
            ""
        };
        writeln!(stdout, "Ticket: {part_of}{ticket}")?;
    }
    if !task.dependencies.is_empty() {
        writeln!(stdout, "Depends on:")?;
        let id_width = widest(task.dependencies.iter().map(|task| task.id.to_string()));
        let state_width = widest(task.dependencies.iter().map(Dependency::shown_state));
        for dependency in task.dependencies {
            let state = dependency.shown_state();
            let Dependency { id, title, .. } = dependency;
            writeln!(stdout, "  {id:>id_width$}  {state:<state_width$}  {title}")?;
        }
    }
    let mark = new_mark()?;
    if !task.changes.is_empty() {
        writeln!(stdout, "Changes:")?;
    }
    for change in &task.changes {
        print_change(&mut stdout, &mark, change)?;
    }
    print_dropped_changes(&mut stdout, &mark, &task.dropped_changes)?;
    if let Some(verdict) = &task.verdict {
        print_verdict(&mut stdout, &mark, verdict)?;
    }
    print_pull_requests(&mut stdout, &mark, &task.pull_requests)?;
    print_report(&mut stdout, &mark, task.report.as_ref())?;
    print_attachments(&mut stdout, task.attachments)?;
    if !task.stuck_reasons.is_empty() {
        writeln!(stdout, "Said to be stuck:")?;
        for StuckReason { at_ms, reason } in task.stuck_reasons {
            let text = mark.around(&reason.worker, &reason.text);
            write!(stdout, "{}\n{text}", local_time(at_ms)?)?;
        }
    }
    if let Some(description) = task.description {
        writeln!(stdout, "\n{}", description.trim_end())?;
    }
    Ok(())
}

fn print_attachments(out: &mut impl Write, attachments: Vec<Attachment>) -> io::Result<()> {
    if attachments.is_empty() {
        return Ok(());
    }
    writeln!(out, "Attachments:")?;
    let id_width = widest(attachments.iter().map(|each| each.id.to_string()));
    let label_width = widest(attachments.iter().map(|each| each.label));
    for attachment in attachments {
        let Attachment { id, label, .. } = attachment;
        let author = attachment.worker.as_deref().unwrap_or("the host side");
        let change = attachment.change;
        let change = change.map_or(String::new(), |key| format!(", on {key}"));
        writeln!(
            out,
            "  {id:>id_width$}  {label:<label_width$}  by {author}{change}"
        )?;
    }
    Ok(())
}

pub fn widest(cells: impl Iterator<Item = impl AsRef<str>>) -> usize {
    cells.map(|cell| cell.as_ref().len()).max().unwrap_or(0)
}

impl From<host::TaskSummary> for Summary {
    fn from(task: host::TaskSummary) -> Self {
        Self {
            id: task.id,
            kind: TaskKind::from_wire(task.kind()).map_or(UNKNOWN, TaskKind::as_str),
            is_part_of_ticket: task.is_part_of_ticket,
            minimum_risk: task
                .minimum_risk
                .map(|_| risk_in_words(task.minimum_risk())),
            priority: Priority::from_wire(task.priority()).map_or(UNKNOWN, Priority::as_str),
            state: state_in_words(&task),
            is_rejected: is_rejected(&task),
            is_sent_back: task.claim.as_ref().map(|claim| claim.is_sent_back),
            is_approved: task.claim.as_ref().map(|claim| claim.is_approved),
            stage: task
                .claim
                .as_ref()
                .filter(|claim| claim.stage.is_some())
                .map(|claim| Stage::from_wire(claim.stage()).map_or(UNKNOWN, Stage::as_str)),
            stage_change: task
                .claim
                .as_ref()
                .and_then(|claim| claim.stage_change.clone()),
            stage_round: task.claim.as_ref().and_then(|claim| claim.stage_round),
            is_holder_silent: task.claim.as_ref().map(|claim| claim.is_worker_silent),
            is_stuck: task.claim.as_ref().map(|claim| claim.is_stuck),
            holder: task.claim.map(|claim| claim.worker),
            project: task.project,
            repository: task.repository,
            title: task.title,
            ticket: task.ticket,
            depends_on: task.depends_on,
            cancelled_dependencies: task.cancelled_dependencies,
        }
    }
}

impl From<host::StuckReason> for StuckReason {
    fn from(said: host::StuckReason) -> Self {
        let host::StuckReason {
            worker,
            at_ms,
            text,
        } = said;
        Self {
            at_ms,
            reason: WorkersText { worker, text },
        }
    }
}

impl From<host::TaskSummary> for Dependency {
    fn from(task: host::TaskSummary) -> Self {
        Self {
            id: task.id,
            state: state_in_words(&task),
            is_rejected: is_rejected(&task),
            title: task.title,
        }
    }
}

fn is_rejected(task: &host::TaskSummary) -> Option<bool> {
    (task.state() == host::TaskState::Cancelled).then_some(task.is_rejected)
}

fn state_in_words(task: &host::TaskSummary) -> &'static str {
    TaskState::from_wire(task.state()).map_or(UNKNOWN, TaskState::as_str)
}
