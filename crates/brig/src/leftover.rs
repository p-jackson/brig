use std::io::{self, Write};

use anyhow::Result;
use brig_coordinator::Paths;
use brig_proto::host::{self, DeleteLeftoverRequest, ListLeftoversRequest, RemainingRef};
use serde::Serialize;

use crate::client::{WORKTREE_CALL_LIMIT, call, call_within};
use crate::output::{local_time, print_json, warn};
use crate::task::widest;

#[derive(Serialize)]
struct Report {
    leftovers: Vec<Leftover>,
}

#[derive(Serialize)]
struct Leftover {
    id: i64,
    task_id: i64,
    path: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    commit: Option<String>,
    kept_at_ms: i64,
}

impl From<host::Leftover> for Leftover {
    fn from(leftover: host::Leftover) -> Self {
        Self {
            id: leftover.id,
            task_id: leftover.task_id,
            path: leftover.path,
            commit: leftover.commit,
            kept_at_ms: leftover.kept_at_ms,
        }
    }
}

pub fn list(paths: &Paths, json: bool) -> Result<()> {
    let request = ListLeftoversRequest {};
    let answer = call(paths, async |client| client.list_leftovers(request).await)?;
    let leftovers = answer.leftovers.into_iter().map(Into::into).collect();
    let report = Report { leftovers };
    if json {
        return print_json(&report);
    }
    let leftovers = report.leftovers;
    let id_width = widest(leftovers.iter().map(|each| each.id.to_string()));
    let task_width = widest(leftovers.iter().map(|each| each.task_id.to_string()));
    let mut stdout = io::stdout().lock();
    for leftover in leftovers {
        let kept_at = local_time(leftover.kept_at_ms)?;
        let Leftover {
            id,
            task_id,
            path,
            commit,
            ..
        } = leftover;
        let commit = commit.map_or(String::new(), |id| format!("commit {id} in "));
        writeln!(
            stdout,
            "{id:>id_width$}  of Task {task_id:<task_width$}  kept {kept_at}  {commit}{path}"
        )?;
    }
    Ok(())
}

pub fn delete(paths: &Paths, id: i64) -> Result<()> {
    let request = DeleteLeftoverRequest { id };
    let answer = call_within(WORKTREE_CALL_LIMIT, paths, async |client| {
        client.delete_leftover(request).await
    })?;
    if let Some(RemainingRef { name, checkout }) = answer.remaining_ref {
        warn(&format!(
            "the checkout {checkout} is missing, so `{name}` may still hold the commit there. \
             Once the checkout is back, the Coordinator deletes that ref the next time it starts. \
             If you moved the checkout, run `git -C <its new path> update-ref -d {name}`"
        ));
    }
    if let Some(Leftover { id, path, .. }) = answer.worktree.map(Into::into) {
        let mut stdout = io::stdout().lock();
        writeln!(
            stdout,
            "its review worktree was edited or could not be checked, so it is now Leftover {id}: \
             {path}"
        )?;
    }
    Ok(())
}
