use std::io::{self, Write};
use std::time::Duration;

use anyhow::Result;
use brig_coordinator::Paths;
use brig_domain::in_words;
use brig_proto::host::{self, ListWorkersRequest, PaneStanding, WorkerStanding};
use serde::Serialize;

use crate::client::call;
use crate::output::{local_time, print_json};
use crate::sbx::{Listing, Sandbox, State};
use crate::task::UNKNOWN;

#[derive(Serialize)]
struct Report {
    workers: Vec<Worker>,
}

#[derive(Serialize)]
struct Worker {
    name: String,
    standing: &'static str,
    port: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    repository: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    task_id: Option<i64>,
    is_silent: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    idle_ms: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    last_check_in_at_ms: Option<i64>,
    is_listening: bool,
    pane: &'static str,
    sandbox: ItsSandbox,
    brig_worker_version: String,
    kit_hash: String,
}

#[derive(Serialize)]
struct ItsSandbox {
    name: String,
    state: String,
}

pub fn list(paths: &Paths, json: bool) -> Result<()> {
    let answer = call(paths, async |client| {
        client.list_workers(ListWorkersRequest {}).await
    })?;
    let listing = if answer.workers.is_empty() {
        None
    } else {
        Listing::read()
            .inspect_err(|error| {
                let _ = writeln!(
                    io::stderr(),
                    "warning: could not ask sbx about the Sandboxes: {error:#}"
                );
            })
            .ok()
    };
    let workers = answer
        .workers
        .into_iter()
        .map(|worker| Worker::new(worker, listing.as_ref()))
        .collect();
    let report = Report { workers };
    if json {
        return print_json(&report);
    }
    let mut stdout = io::stdout().lock();
    for worker in report.workers {
        worker.write(&mut stdout)?;
    }
    Ok(())
}

impl Worker {
    fn new(worker: host::Worker, listing: Option<&Listing>) -> Self {
        let standing = match worker.standing() {
            WorkerStanding::Pending => "pending",
            WorkerStanding::PortTaken => "port_taken",
            WorkerStanding::Live => "live",
            WorkerStanding::Removed => "removed",
            WorkerStanding::Unspecified => UNKNOWN,
        };
        let pane = match worker.pane() {
            PaneStanding::NoPane => "no_pane",
            PaneStanding::PaneOpen => "pane_open",
            PaneStanding::Looping => "looping",
            PaneStanding::NotKnownYet => "not_known_yet",
            PaneStanding::Unspecified => UNKNOWN,
        };
        let sandbox = Sandbox::of_worker(&worker.name);
        let state = match sandbox.state(listing) {
            State::Missing => "missing".into(),
            State::Unknown => UNKNOWN.into(),
            State::Is(state) => state,
        };
        Self {
            standing,
            port: worker.port,
            repository: worker.repository,
            task_id: worker.task_id,
            is_silent: worker.is_silent,
            idle_ms: worker.idle_ms,
            last_check_in_at_ms: worker.last_check_in_at_ms,
            is_listening: worker.is_listening,
            pane,
            sandbox: ItsSandbox {
                name: sandbox.name().into(),
                state,
            },
            brig_worker_version: worker.brig_worker_version,
            kit_hash: worker.kit_hash,
            name: worker.name,
        }
    }

    fn write(&self, out: &mut impl Write) -> Result<()> {
        writeln!(out, "{}", self.name)?;
        match self.standing {
            "pending" => writeln!(out, "  Standing: unfinished")?,
            "port_taken" => writeln!(out, "  Standing: port {} taken", self.port)?,
            "removed" => writeln!(out, "  Standing: being removed")?,
            standing => writeln!(out, "  Standing: {standing}")?,
        }
        let repository = self.repository.as_deref().unwrap_or("none");
        writeln!(out, "  Repository: {repository}")?;
        match self.task_id {
            Some(task) if self.is_silent => writeln!(out, "  Task: {task}, silent")?,
            Some(task) => writeln!(out, "  Task: {task}")?,
            None => writeln!(out, "  Task: none")?,
        }
        if let Some(idle_ms) = self.idle_ms {
            let idle = in_words(Duration::from_millis(idle_ms));
            writeln!(out, "  Idle for: {idle}")?;
        }
        let last_check_in = self.last_check_in_at_ms.map(local_time).transpose()?;
        let last_check_in = last_check_in.as_deref().unwrap_or("never");
        writeln!(out, "  Last check-in: {last_check_in}")?;
        let listening = if self.is_listening { "yes" } else { "no" };
        writeln!(out, "  Listening: {listening}")?;
        writeln!(out, "  Pane: {}", self.pane.replace('_', " "))?;
        let ItsSandbox { name, state } = &self.sandbox;
        writeln!(out, "  Sandbox: {name}, {state}")?;
        writeln!(out, "  brig-worker: {}", self.brig_worker_version)?;
        writeln!(out, "  Kit hash: {}", self.kit_hash)?;
        Ok(())
    }
}
