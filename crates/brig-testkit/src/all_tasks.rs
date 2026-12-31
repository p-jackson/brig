use std::fs;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, Result};
use brig_coordinator::{Clock, ClockHands, Coordinator, Door, Paths, run};
use brig_domain::sandbox_name;
use brig_proto::host::{
    AddTasksRequest, CancelTaskRequest, EditTaskRequest, NewTask, Priority, RiskLevel, TaskKind,
};
use jiff::Timestamp;
use tokio::runtime::Builder;
use tokio::sync::oneshot;

use crate::checkout::{commit, git, head};
use crate::scenario::{empty, live_worker, register_a_fixture};
use crate::worker::CallingWorker;

const DAY: Duration = Duration::from_hours(24);

struct Scene<'a> {
    coordinator: &'a Arc<Coordinator>,
    paths: &'a Paths,
}

pub fn all_tasks(paths: &Paths) -> Result<()> {
    empty(paths)?;
    let (time, clock) = Clock::set_at(Timestamp::now().checked_sub(30 * DAY)?);
    let (done, is_done) = oneshot::channel();
    let runtime = Builder::new_multi_thread().enable_all().build()?;
    let mut built = None;
    let board = async |coordinator: Arc<Coordinator>, _listener, _stop| {
        let coordinator = &coordinator;
        built = Some(Scene { coordinator, paths }.build(&time).await);
        let _ = done.send(());
    };
    let stop = async {
        let _ = is_done.await;
    };
    runtime.block_on(run(paths, clock, board, stop))?;
    built.context("the Coordinator stopped first")?
}

impl Scene<'_> {
    async fn build(&self, time: &ClockHands) -> Result<()> {
        for name in ["research", "shop"] {
            let name = name.parse()?;
            self.coordinator.create_project(&name, Door::Socket).await?;
        }
        let ada = live_worker(self.coordinator, "ada", None).await?;
        let mut ada = CallingWorker::connect(&ada).await?;

        self.add(report("Measure how many webhooks fail", &[]))
            .await?;
        let volume = ada.takes_a_task().await?;
        ada.reports(volume).await?;
        let old = self.add(report("Try the queue we had before", &[])).await?;
        self.cancel(old, Some("The vendor has shut it down."))
            .await?;
        time.pass(20 * DAY);

        self.add(report("List the queue libraries", &[])).await?;
        let libraries = ada.takes_a_task().await?;
        ada.reports(libraries).await?;
        let compare = report("Compare the queue libraries", &[volume, libraries]);
        self.add(compare).await?;
        let compare = ada.takes_a_task().await?;
        ada.plans(compare, &[]).await?;
        let prototype = self
            .add(NewTask {
                priority: Some(Priority::High.into()),
                ..report("Prototype the chosen queue", &[compare])
            })
            .await?;
        self.add(report("Write up the choice", &[compare, prototype]))
            .await?;
        self.build_the_shop().await?;
        time.pass(10 * DAY);
        Ok(())
    }

    async fn build_the_shop(&self) -> Result<()> {
        let repository = register_a_fixture(self.coordinator, self.paths, "shop").await?;
        let home = self.paths.config_file();
        let checkout = home.with_file_name("checkouts").join("shop");
        let sandboxes = home.with_file_name("sandboxes");
        let base = head(&checkout)?;
        let mut workers = Vec::new();
        for name in ["shop-1", "shop-2", "shop-3"] {
            let worker = live_worker(self.coordinator, name, Some(repository.clone())).await?;
            workers.push(CallingWorker::connect(&worker).await?);
        }
        let [first, second, third] = &mut workers[..] else {
            unreachable!("there are three");
        };

        let retry = self
            .add(NewTask {
                ticket: Some("ada/shop#12".into()),
                priority: Some(Priority::High.into()),
                ..pull_request("Retry failed webhooks", &[])
            })
            .await?;
        first.takes_a_task().await?;
        let built = a_sandbox_commits(&checkout, &sandboxes, "shop-1")?;
        first.builds(retry, &base, &built).await?;
        first.asks_for_a_review(retry, &built).await?;

        let importer = self.add(pull_request("Drop the CSV importer", &[])).await?;
        second.takes_a_task().await?;
        second.is_stuck(importer).await?;

        let title = "Keep the keyboard focus in the cart drawer";
        let focus = self.add(pull_request(title, &[])).await?;
        third.takes_a_task().await?;
        let built = a_sandbox_commits(&checkout, &sandboxes, "shop-3")?;
        third.builds(focus, &base, &built).await?;
        third.fails_its_checks(focus, &built).await?;

        let gives_up = pull_request("Alert when a webhook gives up", &[retry]);
        self.add(NewTask {
            ticket: Some("ada/shop#12".into()),
            is_part_of_ticket: true,
            minimum_risk: Some(RiskLevel::High.into()),
            description: Some(
                "- After eight attempts\n- To the address in the settings\n\n\
                 The template is <b>not</b> written yet."
                    .into(),
            ),
            ..gives_up
        })
        .await?;
        let bundle = self.add(pull_request("Shrink the bundle", &[])).await?;
        let edit = EditTaskRequest {
            id: bundle,
            title: Some(
                "Shrink the bundle of the cart page, which has grown by half since the date \
                 picker and both of its translations were added to it"
                    .into(),
            ),
            ..Default::default()
        };
        let edit = edit.try_into()?;
        self.coordinator.edit_task(&edit, Door::Socket).await?;
        let picker = self
            .add(pull_request("Replace the date picker", &[]))
            .await?;
        self.add(pull_request("Translate the date picker", &[picker]))
            .await?;
        self.cancel(picker, None).await
    }

    async fn add(&self, task: NewTask) -> Result<i64> {
        let tasks = AddTasksRequest { tasks: vec![task] }.try_into()?;
        let added = self.coordinator.add_tasks(&tasks, Door::Socket).await?;
        Ok(added.ids.first().context("no Task was added")?.0)
    }

    async fn cancel(&self, id: i64, reason: Option<&str>) -> Result<()> {
        let reason = reason.map(Into::into);
        let cancel = CancelTaskRequest { id, reason }.try_into()?;
        self.coordinator.cancel_task(&cancel, Door::Socket).await?;
        Ok(())
    }
}

fn report(title: &str, depends_on: &[i64]) -> NewTask {
    NewTask {
        project: "research".into(),
        kind: TaskKind::Report.into(),
        title: title.into(),
        description: Some(format!("- {title}")),
        depends_on: depends_on.into(),
        ..Default::default()
    }
}

fn pull_request(title: &str, depends_on: &[i64]) -> NewTask {
    NewTask {
        project: "shop".into(),
        kind: TaskKind::PullRequest.into(),
        repository: Some("shop".into()),
        ..report(title, depends_on)
    }
}

fn a_sandbox_commits(checkout: &Path, sandboxes: &Path, worker: &str) -> Result<String> {
    let sandbox = sandboxes.join(worker);
    fs::create_dir_all(sandboxes)?;
    let (from, to) = (checkout.as_os_str(), sandbox.as_os_str());
    git(sandboxes, ["clone".as_ref(), "--quiet".as_ref(), from, to])?;
    let upload = sandboxes.join(format!("{worker}.sh"));
    let script = format!("exec git upload-pack \"{}\"\n", sandbox.display());
    fs::write(&upload, script)?;
    let name = sandbox_name(worker);
    let setting = |key| format!("remote.sandbox-{name}.{key}");
    git(checkout, ["config", &setting("url"), "/workspace"])?;
    let upload = format!("sh {}", upload.display());
    git(checkout, ["config", &setting("uploadpack"), &upload])?;
    commit(&sandbox, &[("change.txt", worker)])
}
