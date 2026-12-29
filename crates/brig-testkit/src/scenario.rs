use std::fs;

use anyhow::Result;
use brig_coordinator::{Clock, NewWorker, Paths, with_coordinator};
use tokio::runtime::Builder;

pub struct LiveWorker {
    pub name: String,
    pub token: String,
    pub port: u16,
}

pub fn one_live_worker(paths: &Paths) -> Result<LiveWorker> {
    fs::write(paths.config_file(), "worker_ports = \"os\"\n")?;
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
