use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::{Context, Result, bail};
use brig_coordinator::{Clock, Coordinator, Door, Paths, run, with_coordinator};
use brig_domain::{NewWorker, RepositoryName};
use brig_proto::host::{AddRepositoryRequest, AddTasksRequest, NewTask, TaskKind};
use serde_json::{Value, json};
use tokio::runtime::Builder;
use tokio::sync::oneshot;

use crate::alerts::alert_command;
use crate::all_tasks::all_tasks;
use crate::attachments::attachments;
use crate::browser::browser_command;
use crate::checkout::fixture_checkout;
use crate::follow_ups::follow_ups;
use crate::in_progress::in_progress;
use crate::ports::{PORTS_OF_ONE_HOME, leave_worker_ports_to, worker_ports};
use crate::refusals::refusals;
use crate::usage::usage;
use crate::usage_by_stage::usage_by_stage;
use crate::verdicts::{unchecked_base, verdicts};

const OPENED: &str = "opened";
const ALERTS: &str = "alerts";

pub struct LiveWorker {
    pub id: i64,
    pub name: String,
    pub token: String,
    pub port: u16,
}

impl LiveWorker {
    pub fn leaves_its_access(&self, paths: &Paths) -> Result<()> {
        let access = json!({
            "BRIG_COORDINATOR_URL": format!("http://127.0.0.1:{}", self.port),
            "BRIG_WORKER_TOKEN": self.token,
            "SANDBOX_NAME": self.name,
        });
        let directory = paths.config_file().with_file_name("access");
        fs::create_dir_all(&directory)?;
        let file = directory.join(format!("{}.json", self.name));
        fs::write(file, access.to_string())?;
        Ok(())
    }

    pub fn with_access(file: &Path) -> Result<Self> {
        let access: Value = serde_json::from_slice(&fs::read(file)?)?;
        let given = |name: &str| access.get(name)?.as_str();
        let url = given("BRIG_COORDINATOR_URL").and_then(|url| url.rsplit_once(':'));
        let (_, port) = url.context("the access names no port")?;
        Ok(Self {
            id: 0,
            name: given("SANDBOX_NAME").context("it names no Worker")?.into(),
            token: given("BRIG_WORKER_TOKEN")
                .context("it has no token")?
                .into(),
            port: port.parse()?,
        })
    }
}

pub fn build_scenario(name: &str, paths: &Paths) -> Result<()> {
    if let Some(name) = name.strip_suffix("-with-free-workers") {
        build_scenario(name, paths)?;
        return free_workers(paths);
    }
    match name {
        "empty" => empty(paths),
        "all-tasks" => all_tasks(paths),
        "attachments" => attachments(paths),
        "follow-ups" => follow_ups(paths),
        "in-progress" => in_progress(paths),
        "refusals" => refusals(paths),
        "usage" => usage(paths),
        "usage-by-stage" => usage_by_stage(paths),
        "verdicts" => verdicts(paths),
        "unchecked-base" => unchecked_base(paths),
        "held-task" => held_task(paths),
        "held-pull-request-task" => worker_holding_a_pull_request_task(paths).map(drop),
        _ => bail!("there is no scenario named {name}"),
    }
}

pub fn build_scenario_for(holder: Option<u32>, name: &str, home: &Path) -> Result<()> {
    build_scenario(name, &Paths::under(home))?;
    leave_worker_ports_to(holder, home)
}

pub fn empty(paths: &Paths) -> Result<()> {
    let file = paths.config_file();
    let home = file.parent().context("the configuration has no home")?;
    let ports = worker_ports(home)?;
    let (first, last) = ports.into_inner();
    let browser = browser_command(&opened_in(paths))?;
    let alerts = alert_command(&alerts_in(paths))?;
    let config = format!(
        "worker_ports = \"{first}-{last}\"\nboard_port = \"os\"\nbrowser_command = {browser}\n\
         alert_command = {alerts}\n"
    );
    fs::write(file, config)?;
    Ok(())
}

pub fn opened_in(paths: &Paths) -> PathBuf {
    paths.config_file().with_file_name(OPENED)
}

pub fn alerts_in(paths: &Paths) -> PathBuf {
    paths.config_file().with_file_name(ALERTS)
}

pub fn one_live_worker(paths: &Paths) -> Result<LiveWorker> {
    let mut workers = live_workers(paths, &["brig-1"], Some("brig"))?;
    workers.pop().context("no Worker was registered")
}

pub fn live_workers_of_a_repository(paths: &Paths, names: &[&str]) -> Result<Vec<LiveWorker>> {
    live_workers(paths, names, Some("brig"))
}

pub fn live_workers_with_no_repository(paths: &Paths, names: &[&str]) -> Result<Vec<LiveWorker>> {
    live_workers(paths, names, None)
}

pub fn one_pending_worker(paths: &Paths, name: &str) -> Result<LiveWorker> {
    build(paths, async |coordinator| {
        pending_worker(coordinator, name, None).await
    })
}

fn live_workers(
    paths: &Paths,
    names: &[&str],
    repository_name: Option<&str>,
) -> Result<Vec<LiveWorker>> {
    build(paths, async |coordinator| {
        let repository_name = match repository_name {
            None => None,
            Some(name) => Some(register_a_fixture(coordinator, paths, name).await?),
        };
        let mut workers = Vec::with_capacity(names.len());
        for &name in names {
            workers.push(live_worker(coordinator, name, repository_name.clone()).await?);
        }
        Ok(workers)
    })
}

fn free_workers(paths: &Paths) -> Result<()> {
    let runtime = Builder::new_current_thread().enable_all().build()?;
    let clock = Clock::system();
    runtime.block_on(with_coordinator(paths, clock, async |coordinator| {
        let taken = coordinator.workers().await?.len();
        let names = ["accounts-and-invoices", "basket-and-checkout"];
        for name in names.iter().take(usize::from(PORTS_OF_ONE_HOME) - taken) {
            live_worker(coordinator, name, None).await?;
        }
        Ok(())
    }))?
}

fn held_task(paths: &Paths) -> Result<()> {
    build(paths, async |coordinator| {
        let worker = worker_holding_a_task(coordinator).await?;
        worker.leaves_its_access(paths)
    })
}

pub async fn worker_holding_a_task(coordinator: &Arc<Coordinator>) -> Result<LiveWorker> {
    let worker = live_worker(coordinator, "ada", None).await?;
    let task = NewTask {
        project: "web".into(),
        kind: TaskKind::Report.into(),
        title: "Look into caching".into(),
        description: Some("- What is there?".into()),
        ..Default::default()
    };
    hand_over(coordinator, &worker, task).await?;
    Ok(worker)
}

pub fn worker_holding_a_pull_request_task(paths: &Paths) -> Result<LiveWorker> {
    build(paths, async |coordinator| {
        let repository = register_a_fixture(coordinator, paths, "brig").await?;
        let task = NewTask {
            project: "web".into(),
            kind: TaskKind::PullRequest.into(),
            repository: Some(repository.to_string()),
            title: "Cache the answers".into(),
            description: Some("- For a minute".into()),
            ..Default::default()
        };
        let worker = live_worker(coordinator, "brig-1", Some(repository)).await?;
        hand_over(coordinator, &worker, task).await?;
        Ok(worker)
    })
}

pub async fn add_task(coordinator: &Coordinator, task: NewTask) -> Result<i64> {
    let tasks = AddTasksRequest { tasks: vec![task] }.try_into()?;
    let added = coordinator.add_tasks(&tasks, Door::Socket).await?;
    Ok(added.ids.first().context("no Task was added")?.0)
}

async fn hand_over(coordinator: &Coordinator, worker: &LiveWorker, task: NewTask) -> Result<()> {
    coordinator
        .create_project(&"web".parse()?, Door::Socket)
        .await?;
    add_task(coordinator, task).await?;
    let claimed = coordinator.next_task(worker.id).await?;
    claimed.context("the Worker was handed no Task")?;
    Ok(())
}

fn build<T>(paths: &Paths, act: impl AsyncFnOnce(&Arc<Coordinator>) -> Result<T>) -> Result<T> {
    empty(paths)?;
    let runtime = Builder::new_current_thread().enable_all().build()?;
    runtime.block_on(with_coordinator(
        paths,
        Clock::system(),
        async |coordinator| act(coordinator).await,
    ))?
}

pub fn build_while_it_runs(
    paths: &Paths,
    clock: Clock,
    act: impl AsyncFnOnce(&Arc<Coordinator>) -> Result<()>,
) -> Result<()> {
    empty(paths)?;
    let (done, is_done) = oneshot::channel();
    let runtime = Builder::new_multi_thread().enable_all().build()?;
    let mut built = None;
    let board = async |coordinator: Arc<Coordinator>, _listener, _stop| {
        built = Some(act(&coordinator).await);
        let _ = done.send(());
    };
    let stop = async {
        let _ = is_done.await;
    };
    runtime.block_on(run(paths, clock, board, stop))?;
    built.context("the Coordinator stopped first")?
}

pub async fn register_a_fixture(
    coordinator: &Coordinator,
    paths: &Paths,
    name: &str,
) -> Result<RepositoryName> {
    let origin = "https://github.com/p-jackson/brig.git";
    register_a_fixture_of(coordinator, paths, name, origin).await
}

pub async fn register_a_fixture_of(
    coordinator: &Coordinator,
    paths: &Paths,
    name: &str,
    origin: &str,
) -> Result<RepositoryName> {
    let checkout = paths.config_file().with_file_name("checkouts").join(name);
    fixture_checkout(&checkout, origin)?;
    let request = AddRepositoryRequest {
        name: name.into(),
        path: checkout
            .into_os_string()
            .into_string()
            .ok()
            .context("the checkout's path is not UTF-8")?,
        ..Default::default()
    };
    let repository = request.try_into()?;
    coordinator
        .add_repository(&repository, Door::Socket)
        .await?;
    Ok(repository.name)
}

pub async fn live_worker(
    coordinator: &Arc<Coordinator>,
    name: &str,
    repository: Option<RepositoryName>,
) -> Result<LiveWorker> {
    let worker = pending_worker(coordinator, name, repository).await?;
    coordinator
        .confirm_worker(&name.parse()?, Door::Socket)
        .await?;
    Ok(worker)
}

pub async fn pending_worker(
    coordinator: &Arc<Coordinator>,
    name: &str,
    repository: Option<RepositoryName>,
) -> Result<LiveWorker> {
    let worker = NewWorker {
        name: Some(name.parse()?),
        repository,
        brig_worker_version: "0.1.0".into(),
        kit_hash: "0".repeat(64),
        kits: vec!["org/own:1".into()],
    };
    let registration = coordinator.register_worker(worker, Door::Socket).await?;
    Ok(LiveWorker {
        id: registration.worker,
        name: name.into(),
        token: registration.token.as_str().into(),
        port: registration.port,
    })
}
