use std::fs;

use anyhow::{Context, Result, bail};
use brig_coordinator::{Clock, Coordinator, Door, NewWorker, Paths, with_coordinator};
use brig_domain::RepositoryName;
use brig_proto::host::AddRepositoryRequest;
use tokio::runtime::Builder;

use crate::checkout::fixture_checkout;

const CONFIG: &str = "worker_ports = \"os\"\nboard_port = \"os\"\n";

pub struct LiveWorker {
    pub name: String,
    pub token: String,
    pub port: u16,
}

pub fn build_scenario(name: &str, paths: &Paths) -> Result<()> {
    match name {
        "empty" => empty(paths),
        _ => bail!("there is no scenario named {name}"),
    }
}

pub fn empty(paths: &Paths) -> Result<()> {
    fs::write(paths.config_file(), CONFIG)?;
    Ok(())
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
    empty(paths)?;
    let runtime = Builder::new_current_thread().enable_all().build()?;
    runtime.block_on(with_coordinator(
        paths,
        Clock::system(),
        async |coordinator| {
            let repository_name = match repository_name {
                None => None,
                Some(name) => Some(register_a_fixture(coordinator, paths, name).await?),
            };
            let mut workers = Vec::with_capacity(names.len());
            for &name in names {
                let registration = coordinator
                    .register_worker(NewWorker {
                        name: name.into(),
                        repository_name: repository_name.clone(),
                        brig_worker_version: "0.1.0".into(),
                        kit_hash: "0".repeat(64),
                    })
                    .await?;
                coordinator.confirm_worker(name).await?;
                workers.push(LiveWorker {
                    name: name.into(),
                    token: registration.token.as_str().into(),
                    port: registration.port,
                });
            }
            Ok(workers)
        },
    ))?
}

async fn register_a_fixture(
    coordinator: &Coordinator,
    paths: &Paths,
    name: &str,
) -> Result<RepositoryName> {
    let checkout = paths.config_file().with_file_name("checkouts").join(name);
    fixture_checkout(&checkout, "https://github.com/p-jackson/brig.git")?;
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
