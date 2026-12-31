use std::path::PathBuf;
use std::sync::Arc;

use anyhow::Result;
use brig_coordinator::{Clock, Coordinator, Door, Paths};
use brig_domain::RepositoryName;
use brig_proto::host::{NewTask, TaskKind};
use brig_proto::worker::{
    ChangeValues, ChecksResult, PlannedChange, Recommendation, ReviewResult, Reviewer, RiskLevel,
};

use crate::all_tasks::a_sandbox_commits;
use crate::checkout::{commit, head};
use crate::scenario::{
    add_task, build_while_it_runs, live_worker, pending_worker, register_a_fixture,
};
use crate::worker::CallingWorker;

const PASSES: ReviewResult = ReviewResult::Pass;
const LONG_TITLE: &str = "\
Shrink the bundle of the cart page, which has grown by half since the date picker and both of its \
translations were added to it";

struct Scene<'a> {
    coordinator: &'a Arc<Coordinator>,
    paths: &'a Paths,
    repository: RepositoryName,
    checkout: PathBuf,
    base: String,
}

struct Builder {
    worker: CallingWorker,
    task: i64,
    head: String,
}

pub fn in_progress(paths: &Paths) -> Result<()> {
    build_while_it_runs(paths, Clock::system(), async |coordinator| {
        for name in ["docs", "research", "shop"] {
            let name = name.parse()?;
            coordinator.create_project(&name, Door::Socket).await?;
        }
        research(coordinator, paths).await?;
        let repository = register_a_fixture(coordinator, paths, "shop").await?;
        let checkout = paths.config_file().with_file_name("checkouts").join("shop");
        let scene = Scene {
            coordinator,
            paths,
            repository,
            base: head(&checkout)?,
            checkout,
        };
        scene.build().await?;
        add_task(coordinator, report("docs", "Explain the settings")).await?;
        live_worker(coordinator, "grace", None).await?;
        pending_worker(coordinator, "mary", None).await?;
        Ok(())
    })
}

async fn research(coordinator: &Arc<Coordinator>, paths: &Paths) -> Result<()> {
    let ada = live_worker(coordinator, "ada", None).await?;
    ada.leaves_its_access(paths)?;
    let mut ada = CallingWorker::connect(&ada).await?;
    add_task(coordinator, report("research", "List the queue libraries")).await?;
    let list = ada.takes_a_task().await?;
    ada.reports(list).await?;
    let compare = report("research", "Compare the queue libraries");
    add_task(coordinator, compare).await?;
    let compare = ada.takes_a_task().await?;
    ada.plans(compare, &[]).await
}

impl Scene<'_> {
    async fn build(&self) -> Result<()> {
        self.takes("shop-1", "Let a customer save a cart").await?;

        let mut implements = self.takes("shop-2", "Drop the CSV importer").await?;
        implements.plans(&["csv-importer"], &[]).await?;

        let mut checks = self.takes("shop-3", LONG_TITLE).await?;
        checks.plans(&["cart-bundle"], &[]).await?;
        checks.implements("cart-bundle", Some(&self.base)).await?;
        checks.checks("cart-bundle", ChecksResult::Fail).await?;

        let mut waits = self.takes("shop-4", "Retry failed webhooks").await?;
        waits
            .plans(&["attempts", "schedule"], &["attempts"])
            .await?;
        waits.implements("attempts", Some(&self.base)).await?;
        waits.checks("attempts", ChecksResult::Pass).await?;
        let reviews = [(Reviewer::Code, PASSES), (Reviewer::Security, PASSES)];
        waits.reviews("attempts", &reviews).await?;
        let below = waits.head.clone();
        let sandbox = self.sandboxes().join("shop-4");
        waits.head = commit(&sandbox, &[("schedule.txt", "schedule\n")])?;
        waits.implements("schedule", None).await?;
        waits.checks("schedule", ChecksResult::Fail).await?;
        let changes = [("attempts", &*below), ("schedule", &*waits.head)];
        let recommendation = Recommendation::ReviewFirst;
        let verdict = waits
            .worker
            .recommends(waits.task, recommendation, &changes);
        verdict.await?;
        for title in ["Alert when a webhook gives up", "Show each attempt"] {
            let title = NewTask {
                depends_on: vec![waits.task],
                ..self.pull_request(title)
            };
            add_task(self.coordinator, title).await?;
        }

        let focus = "Keep the keyboard focus in the cart drawer";
        let mut opens = self.takes("shop-5", focus).await?;
        let change = PlannedChange {
            key: "drawer-focus".into(),
            values: Some(ChangeValues {
                risk_level: RiskLevel::Low.into(),
                touches_interface: true,
                ..Default::default()
            }),
        };
        opens.worker.plans_changes(opens.task, vec![change]).await?;
        opens.implements("drawer-focus", Some(&self.base)).await?;
        opens
            .checks("drawer-focus", ChecksResult::NoneFound)
            .await?;
        let reviews = [
            (Reviewer::Code, PASSES),
            (Reviewer::Interface, ReviewResult::CouldNotRun),
        ];
        opens.reviews("drawer-focus", &reviews).await?;
        let changes = [("drawer-focus", &*opens.head)];
        let verdict = opens
            .worker
            .recommends(opens.task, Recommendation::Open, &changes);
        verdict.await?;

        let mut verdict = self.takes("shop-6", "Name the empty states").await?;
        verdict.gets_through("empty-states", &self.base).await
    }

    fn sandboxes(&self) -> PathBuf {
        self.paths.config_file().with_file_name("sandboxes")
    }

    async fn takes(&self, name: &str, title: &str) -> Result<Builder> {
        let worker = live_worker(self.coordinator, name, Some(self.repository.clone())).await?;
        worker.leaves_its_access(self.paths)?;
        let mut worker = CallingWorker::connect(&worker).await?;
        add_task(self.coordinator, self.pull_request(title)).await?;
        let task = worker.takes_a_task().await?;
        let head = a_sandbox_commits(&self.checkout, &self.sandboxes(), name)?;
        Ok(Builder { worker, task, head })
    }

    fn pull_request(&self, title: &str) -> NewTask {
        NewTask {
            kind: TaskKind::PullRequest.into(),
            repository: Some(self.repository.to_string()),
            ticket: title.contains("webhook").then(|| "ada/shop#12".into()),
            is_part_of_ticket: title.contains("webhook"),
            ..report("shop", title)
        }
    }
}

impl Builder {
    async fn plans(&mut self, changes: &[&str], risky: &[&str]) -> Result<()> {
        let changes = changes.iter().map(|&key| PlannedChange {
            key: key.into(),
            values: Some(ChangeValues {
                risk_level: if risky.contains(&key) {
                    RiskLevel::High.into()
                } else {
                    RiskLevel::Low.into()
                },
                ..Default::default()
            }),
        });
        let changes = changes.collect();
        self.worker.plans_changes(self.task, changes).await
    }

    async fn implements(&mut self, change: &str, base: Option<&str>) -> Result<()> {
        let implemented = self.worker.implements(self.task, change, base, &self.head);
        implemented.await
    }

    async fn checks(&mut self, change: &str, result: ChecksResult) -> Result<()> {
        let checked = self.worker.checks(self.task, change, &self.head, result);
        checked.await
    }

    async fn reviews(&mut self, change: &str, results: &[(Reviewer, ReviewResult)]) -> Result<()> {
        self.worker.reviews(self.task, change, results).await
    }

    async fn gets_through(&mut self, change: &str, base: &str) -> Result<()> {
        self.plans(&[change], &[]).await?;
        self.implements(change, Some(base)).await?;
        self.checks(change, ChecksResult::Pass).await?;
        self.reviews(change, &[(Reviewer::Code, PASSES)]).await
    }
}

fn report(project: &str, title: &str) -> NewTask {
    NewTask {
        project: project.into(),
        kind: TaskKind::Report.into(),
        title: title.into(),
        description: Some(format!("- {title}")),
        ..Default::default()
    }
}
