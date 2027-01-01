mod alerts;
mod changes;
mod check_in;
mod checks;
mod command_line;
mod deciding;
mod follow_ups;
mod hello;
mod implement;
mod losing_the_hold;
mod next;
mod opened;
mod refusals;
mod report;
mod review;
mod revise;
mod stopping;
mod tasks;
mod verdict;
mod waiting;
mod waiting_for_review;

use std::fs;

use anyhow::Result;
use brig_testkit::{BrigHome, LiveWorker, RunningCoordinator, built_program};
use snapbox::cmd::{Command, OutputAssert};

fn new_home() -> Result<BrigHome> {
    let home = BrigHome::new(built_program("brig", "brig")?)?;
    fs::create_dir(home.path().join("agent"))?;
    Ok(home)
}

fn brig_worker(home: &BrigHome, url: &str, token: &str) -> Command {
    home.command(env!("CARGO_BIN_EXE_brig-worker"))
        .env("BRIG_COORDINATOR_URL", url)
        .env("BRIG_WORKER_TOKEN", token)
        .env("SANDBOX_NAME", "test")
        .env("HOME", home.path().join("agent"))
}

fn run_as(home: &BrigHome, worker: &LiveWorker, arguments: &[&str]) -> OutputAssert {
    let url = format!("http://127.0.0.1:{}", worker.port);
    brig_worker(home, &url, &worker.token)
        .args(arguments)
        .assert()
        .stderr_eq("")
}

fn start_with_a_project(home: &BrigHome) -> Result<RunningCoordinator> {
    let coordinator = home.start_coordinator()?;
    home.brig(["project", "add", "web"]).assert().code(0);
    Ok(coordinator)
}

fn add_report(home: &BrigHome, title: &str, more: &[&str]) {
    home.brig(["task", "add", "--project", "web", "--kind", "report"])
        .args(["--title", title, "--description", "- What is there?"])
        .args(more)
        .assert()
        .code(0);
}
