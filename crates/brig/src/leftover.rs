use std::io::{self, Write};

use anyhow::Result;
use brig_coordinator::Paths;
use brig_proto::host::{self, DeleteLeftoverRequest, ListLeftoversRequest};
use serde::Serialize;

use crate::client::{WORKTREE_CALL_LIMIT, call, call_within};
use crate::output::{local_time, print_json};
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
    kept_at_ms: i64,
}

impl From<host::Leftover> for Leftover {
    fn from(leftover: host::Leftover) -> Self {
        Self {
            id: leftover.id,
            task_id: leftover.task_id,
            path: leftover.path,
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
            id, task_id, path, ..
        } = leftover;
        writeln!(
            stdout,
            "{id:>id_width$}  of Task {task_id:<task_width$}  kept {kept_at}  {path}"
        )?;
    }
    Ok(())
}

pub fn delete(paths: &Paths, id: i64) -> Result<()> {
    let request = DeleteLeftoverRequest { id };
    call_within(WORKTREE_CALL_LIMIT, paths, async |client| {
        client.delete_leftover(request).await
    })?;
    Ok(())
}
