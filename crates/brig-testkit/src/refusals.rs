use std::fs;
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Result, ensure};
use brig_coordinator::{Clock, Coordinator, Door, Paths, ShownRefusals};
use brig_domain::{TaskId, WorkerRemoval};
use brig_proto::host::{CancelTaskRequest, NewTask, TaskKind};
use tokio::io::AsyncWriteExt;
use tokio::net::TcpStream;
use tokio::time::{sleep, timeout};

use crate::all_tasks::a_sandbox_commits;
use crate::checkout::{commit, head};
use crate::scenario::{LiveWorker, add_task, build_while_it_runs, live_worker, register_a_fixture};
use crate::worker::CallingWorker;

const PATIENCE: Duration = Duration::from_secs(20);
const PAUSE: Duration = Duration::from_millis(20);

pub fn refusals(paths: &Paths) -> Result<()> {
    build_while_it_runs(paths, Clock::system(), async |coordinator| {
        let shop = "shop".parse()?;
        coordinator.create_project(&shop, Door::Socket).await?;
        grace_is_made_again(coordinator, paths).await?;
        ada_leaves_two_leftovers(coordinator, paths).await?;
        let linus = live_worker(coordinator, "linus", None).await?;
        linus.leaves_its_access(paths)?;
        fails_the_token_check(&linus).await?;
        speaks_http1(&linus).await?;
        is_recorded(coordinator, 5).await?;
        mark_every_row(coordinator).await?;
        fails_the_token_check(&linus).await?;
        let count = coordinator.unseen_refusals().await?;
        ensure!(count == 1, "{count} rows are not seen, and not 1");
        Ok(())
    })
}

async fn grace_is_made_again(coordinator: &Arc<Coordinator>, paths: &Paths) -> Result<()> {
    let grace = live_worker(coordinator, "grace", None).await?;
    let mut calling = CallingWorker::connect(&grace).await?;
    calling.asks_for_what_it_may_not_read().await?;
    let removal = WorkerRemoval {
        name: "grace".parse()?,
        is_forced: false,
        id: None,
    };
    coordinator.remove_worker(removal, Door::Socket).await?;
    coordinator.free_worker_name(grace.id).await?;
    let grace = live_worker(coordinator, "grace", None).await?;
    grace.leaves_its_access(paths)?;
    let mut grace = CallingWorker::connect(&grace).await?;
    add_task(coordinator, report("Measure how long a search takes")).await?;
    let task = grace.takes_a_task().await?;
    grace.reports_too_soon(task).await?;
    grace.asks_for_what_it_may_not_read().await
}

async fn ada_leaves_two_leftovers(coordinator: &Arc<Coordinator>, paths: &Paths) -> Result<()> {
    let shop = register_a_fixture(coordinator, paths, "shop").await?;
    let checkout = paths.config_file().with_file_name("checkouts").join("shop");
    let sandboxes = paths.config_file().with_file_name("sandboxes");
    let base = head(&checkout)?;
    let ada = live_worker(coordinator, "ada", Some(shop.clone())).await?;
    ada.leaves_its_access(paths)?;
    let mut ada = CallingWorker::connect(&ada).await?;
    let prototype = NewTask {
        repository: Some(shop.to_string()),
        ..report("Try out a queue for the webhooks")
    };
    add_task(coordinator, prototype).await?;
    let task = ada.takes_a_task().await?;
    let tried = a_sandbox_commits(&checkout, &sandboxes, "ada")?;
    ada.reports_with_a_prototype(task, &tried, "try-a-queue")
        .await?;

    let retry = NewTask {
        kind: TaskKind::PullRequest.into(),
        repository: Some(shop.to_string()),
        ..report("Retry failed webhooks")
    };
    add_task(coordinator, retry).await?;
    let task = ada.takes_a_task().await?;
    let built = commit(&sandboxes.join("ada"), &[("retry.txt", "twice\n")])?;
    ada.builds(task, &base, &built).await?;
    let review = coordinator.open_review(TaskId(task)).await?;
    fs::write(review.path.join("retry.txt"), "three times\n")?;
    let cancel = CancelTaskRequest {
        id: task,
        reason: None,
    };
    let cancel = cancel.try_into()?;
    coordinator.cancel_task(&cancel, Door::Socket).await?;
    timeout(PATIENCE, async {
        while coordinator.leftovers().await?.len() < 2 {
            sleep(PAUSE).await;
        }
        Ok(())
    })
    .await?
}

async fn fails_the_token_check(worker: &LiveWorker) -> Result<()> {
    let guess = LiveWorker {
        token: "a-guess".into(),
        name: worker.name.clone(),
        ..*worker
    };
    let mut guess = CallingWorker::connect(&guess).await?;
    guess.asks_for_what_it_may_not_read().await
}

async fn speaks_http1(worker: &LiveWorker) -> Result<()> {
    let mut connection = TcpStream::connect(("127.0.0.1", worker.port)).await?;
    connection.write_all(b"GET / HTTP/1.1\r\n\r\n").await?;
    Ok(())
}

async fn is_recorded(coordinator: &Coordinator, rows: usize) -> Result<()> {
    timeout(PATIENCE, async {
        while coordinator.refusals().await?.len() < rows {
            sleep(PAUSE).await;
        }
        Ok(())
    })
    .await?
}

async fn mark_every_row(coordinator: &Arc<Coordinator>) -> Result<()> {
    let rows = coordinator.refusals().await?.into_iter();
    let shown = rows.map(|row| ShownRefusals {
        worker_id: row.worker_id,
        kind: row.kind,
        count: row.count,
    });
    coordinator.mark_refusals_seen(shown.collect()).await?;
    Ok(())
}

fn report(title: &str) -> NewTask {
    NewTask {
        project: "shop".into(),
        kind: TaskKind::Report.into(),
        title: title.into(),
        description: Some(format!("- {title}")),
        ..Default::default()
    }
}
