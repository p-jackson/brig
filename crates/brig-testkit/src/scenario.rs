use std::fs;
use std::path::PathBuf;

use anyhow::{Context, Result, bail};
use brig_coordinator::{Clock, Coordinator, Door, NewWorker, Paths, with_coordinator};
use brig_proto::host::{AddTasksRequest, NewTask, TaskKind};
use tokio::runtime::Builder;

use crate::browser::browser_command;

const PORTS: &str = "worker_ports = \"os\"\nboard_port = \"os\"\n";
const OPENED: &str = "opened";

pub struct LiveWorker {
    pub id: i64,
    pub name: String,
    pub token: String,
    pub port: u16,
}

pub fn build_scenario(name: &str, paths: &Paths) -> Result<()> {
    match name {
        "empty" => empty(paths),
        "held-task" => held_task(paths),
        _ => bail!("there is no scenario named {name}"),
    }
}

pub fn empty(paths: &Paths) -> Result<()> {
    let browser = browser_command(&opened_in(paths))?;
    let config = format!("{PORTS}browser_command = {browser}\n");
    fs::write(paths.config_file(), config)?;
    Ok(())
}

pub fn opened_in(paths: &Paths) -> PathBuf {
    paths.config_file().with_file_name(OPENED)
}

pub fn one_live_worker(paths: &Paths) -> Result<LiveWorker> {
    let mut workers = live_workers(paths, &["brig-1"], Some("brig"))?;
    workers.pop().context("no Worker was registered")
}

pub fn live_workers_with_no_repository(paths: &Paths, names: &[&str]) -> Result<Vec<LiveWorker>> {
    live_workers(paths, names, None)
}

fn live_workers(
    paths: &Paths,
    names: &[&str],
    repository_name: Option<&str>,
) -> Result<Vec<LiveWorker>> {
    build(paths, async |coordinator| {
        let mut workers = Vec::with_capacity(names.len());
        for &name in names {
            workers.push(live_worker(coordinator, name, repository_name).await?);
        }
        Ok(workers)
    })
}

fn held_task(paths: &Paths) -> Result<()> {
    build(paths, async |coordinator| {
        worker_holding_a_task(coordinator).await?;
        Ok(())
    })
}

pub async fn worker_holding_a_task(coordinator: &Coordinator) -> Result<LiveWorker> {
    let worker = live_worker(coordinator, "ada", None).await?;
    coordinator
        .create_project(&"web".parse()?, Door::Socket)
        .await?;
    let task = NewTask {
        project: "web".into(),
        kind: TaskKind::Report.into(),
        title: "Look into caching".into(),
        description: Some("- What is there?".into()),
        ..Default::default()
    };
    let tasks = AddTasksRequest { tasks: vec![task] }.try_into()?;
    coordinator.add_tasks(&tasks, Door::Socket).await?;
    let claimed = coordinator.next_task(worker.id).await?;
    claimed.context("the Worker was handed no Task")?;
    Ok(worker)
}

fn build<T>(paths: &Paths, act: impl AsyncFnOnce(&Coordinator) -> Result<T>) -> Result<T> {
    empty(paths)?;
    let runtime = Builder::new_current_thread().enable_all().build()?;
    runtime.block_on(with_coordinator(
        paths,
        Clock::system(),
        async |coordinator| act(coordinator).await,
    ))?
}

async fn live_worker(
    coordinator: &Coordinator,
    name: &str,
    repository_name: Option<&str>,
) -> Result<LiveWorker> {
    let registration = coordinator
        .register_worker(NewWorker {
            name: name.into(),
            repository_name: repository_name.map(Into::into),
            brig_worker_version: "0.1.0".into(),
            kit_hash: "0".repeat(64),
        })
        .await?;
    coordinator.confirm_worker(name).await?;
    Ok(LiveWorker {
        id: registration.worker,
        name: name.into(),
        token: registration.token.as_str().into(),
        port: registration.port,
    })
}
