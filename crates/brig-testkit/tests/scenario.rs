use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, Result};
use brig_coordinator::{Clock, Coordinator, Paths, with_coordinator};
use brig_domain::TaskFilter;
use brig_testkit::worker_holding_a_task;
use jiff::Timestamp;

const MINUTE: Duration = Duration::from_secs(60);

async fn is_silent(coordinator: &Coordinator) -> Result<bool> {
    let tasks = coordinator.tasks(&TaskFilter::default()).await?;
    let claim = tasks.into_iter().find_map(|task| task.claim);
    Ok(claim.context("no Task is held")?.is_worker_silent)
}

async fn on_a_set_clock(
    paths: &Paths,
    clock: &Clock,
    act: impl AsyncFnOnce(&Arc<Coordinator>) -> Result<()>,
) -> Result<()> {
    with_coordinator(paths, clock.clone(), async |coordinator| {
        act(coordinator).await
    })
    .await?
}

#[tokio::test]
async fn a_scenario_has_a_silent_worker_a_restart_and_a_wake_without_waiting() -> Result<()> {
    let directory = tempfile::tempdir()?;
    let paths = Paths::under(directory.path());
    let (time, clock) = Clock::set_at(Timestamp::UNIX_EPOCH);
    on_a_set_clock(&paths, &clock, async |coordinator| {
        let worker = worker_holding_a_task(coordinator).await?;
        assert!(!is_silent(coordinator).await?);
        time.pass(20 * MINUTE);
        assert!(is_silent(coordinator).await?);
        coordinator.next_task(worker.id).await?;
        assert!(!is_silent(coordinator).await?);
        time.pass(20 * MINUTE);
        assert!(is_silent(coordinator).await?);
        Ok(())
    })
    .await?;
    on_a_set_clock(&paths, &clock, async |coordinator| {
        assert!(!is_silent(coordinator).await?);
        time.pass(14 * MINUTE);
        time.sleep(20 * MINUTE);
        assert!(!is_silent(coordinator).await?);
        time.pass(14 * MINUTE);
        assert!(!is_silent(coordinator).await?);
        time.pass(MINUTE);
        assert!(is_silent(coordinator).await?);
        Ok(())
    })
    .await
}
