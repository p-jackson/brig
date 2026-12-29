use std::fs;

use anyhow::{Result, bail};
use brig_coordinator::{Clock, NewWorker, Paths, with_coordinator};
use tokio::runtime::Builder;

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
    empty(paths)?;
    let runtime = Builder::new_current_thread().enable_all().build()?;
    runtime.block_on(with_coordinator(
        paths,
        Clock::system(),
        async |coordinator| {
            let name = "brig-1";
            let registration = coordinator
                .register_worker(NewWorker {
                    name: name.into(),
                    repository_name: Some("brig".into()),
                    brig_worker_version: "0.1.0".into(),
                    kit_hash: "0".repeat(64),
                })
                .await?;
            coordinator.confirm_worker(name).await?;
            Ok(LiveWorker {
                name: name.into(),
                token: registration.token.as_str().into(),
                port: registration.port,
            })
        },
    ))?
}
