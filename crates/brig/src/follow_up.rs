use std::io::{self, Write};

use anyhow::Result;
use brig_coordinator::Paths;
use brig_proto::host::{self, ListFollowUpsRequest, MarkFollowUpRequest};
use clap::Args;
use serde::Serialize;

use crate::client::call;
use crate::output::print_json;
use crate::task::widest;

#[derive(Args)]
pub struct Filter {
    #[arg(long, value_name = "NAME")]
    #[arg(help = "Only the Follow-ups on the Tasks of this Project")]
    project: Option<String>,
    #[arg(long, help = "The ones that are dealt with too")]
    all: bool,
}

#[derive(Serialize)]
struct Report {
    follow_ups: Vec<FollowUp>,
}

#[derive(Serialize)]
struct FollowUp {
    id: i64,
    task_id: i64,
    worker: String,
    is_dealt_with: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    became_task_id: Option<i64>,
}

impl FollowUp {
    fn standing(&self) -> String {
        match (self.is_dealt_with, self.became_task_id) {
            (true, Some(task)) => format!("dealt with, became Task {task}"),
            (true, None) => "dealt with".into(),
            (false, _) => "not dealt with".into(),
        }
    }
}

impl From<host::FollowUp> for FollowUp {
    fn from(follow_up: host::FollowUp) -> Self {
        Self {
            id: follow_up.id,
            task_id: follow_up.task_id,
            worker: follow_up.worker,
            is_dealt_with: follow_up.is_dealt_with,
            became_task_id: follow_up.became_task_id,
        }
    }
}

pub fn list(paths: &Paths, filter: Filter, json: bool) -> Result<()> {
    let request = ListFollowUpsRequest {
        project: filter.project,
        includes_dealt_with: filter.all,
    };
    let answer = call(paths, async |client| client.list_follow_ups(request).await)?;
    let follow_ups = answer.follow_ups.into_iter().map(Into::into).collect();
    let report = Report { follow_ups };
    if json {
        return print_json(&report);
    }
    let follow_ups = report.follow_ups;
    let id_width = widest(follow_ups.iter().map(|each| each.id.to_string()));
    let standing_width = widest(follow_ups.iter().map(FollowUp::standing));
    let task_width = widest(follow_ups.iter().map(|each| each.task_id.to_string()));
    let mut stdout = io::stdout().lock();
    for follow_up in follow_ups {
        let standing = follow_up.standing();
        let FollowUp {
            id,
            task_id,
            worker,
            ..
        } = follow_up;
        writeln!(
            stdout,
            "{id:>id_width$}  {standing:<standing_width$}  on Task {task_id:<task_width$}  \
             by {worker}"
        )?;
    }
    Ok(())
}

pub fn mark(paths: &Paths, id: i64, is_dealt_with: bool) -> Result<()> {
    let request = MarkFollowUpRequest { id, is_dealt_with };
    call(paths, async |client| client.mark_follow_up(request).await)?;
    Ok(())
}
