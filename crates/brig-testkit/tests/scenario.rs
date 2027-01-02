use std::path::Path;
use std::process::Command;
use std::sync::Arc;
use std::time::Duration;
use std::{fs, process};

use anyhow::{Context, Result};
use brig_coordinator::{Clock, Coordinator, Paths, with_coordinator};
use brig_domain::TaskFilter;
use brig_testkit::{build_scenario, one_live_worker, worker_holding_a_task};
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
    build_scenario("empty", &paths)?;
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

#[test]
fn homes_of_one_process_have_ports_apart_and_a_home_keeps_its_own() -> Result<()> {
    let ada = tempfile::tempdir()?;
    let grace = tempfile::tempdir()?;
    let [of_ada, of_grace] = [&ada, &grace].map(|home| Paths::under(home.path()));
    let ports = |paths: &Paths| -> Result<String> {
        let config = fs::read_to_string(paths.config_file())?;
        let ports = config.lines().find(|line| line.starts_with("worker_ports"));
        Ok(ports.context("no ports are set")?.to_owned())
    };
    one_live_worker(&of_ada)?;
    let at_first = ports(&of_ada)?;
    one_live_worker(&of_grace)?;
    assert_ne!(ports(&of_grace)?, at_first);
    build_scenario("empty", &of_ada)?;
    assert_eq!(ports(&of_ada)?, at_first);
    Ok(())
}

#[test]
fn the_scenario_program_shares_one_pool_whatever_the_temporary_directory_is() -> Result<()> {
    let homes = [tempfile::tempdir()?, tempfile::tempdir()?];
    let process = process::id().to_string();
    let mut shares = Vec::new();
    for (home, holder) in homes.iter().zip([None, Some(&process)]) {
        let status = Command::new(env!("CARGO_BIN_EXE_scenario"))
            .arg("empty")
            .arg(home.path())
            .args(holder)
            .env("TMPDIR", home.path())
            .status()?;
        assert!(status.success());
        let share = fs::read_to_string(home.path().join("share-of-ports"))?;
        let record = fs::read_to_string(Path::new("/tmp/brig-test-ports").join(&share))?;
        let (held_by, _) = record.split_once('\n').context("nothing holds it")?;
        assert_eq!(held_by, holder.map_or("no process", String::as_str));
        shares.push(share);
    }
    assert_ne!(shares[0], shares[1]);
    Ok(())
}
