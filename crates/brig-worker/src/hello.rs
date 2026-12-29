use std::io::{self, Write};

use anyhow::Result;
use brig_proto::worker::HelloRequest;

use crate::client::Coordinator;

pub async fn run() -> Result<()> {
    let coordinator = Coordinator::from_environment()?;
    let mut client = coordinator.connect().await?;
    let worker = client
        .hello(HelloRequest {})
        .await
        .map_err(|status| coordinator.error(&status))?
        .into_inner();
    let repository = worker.repository_name.as_deref().unwrap_or("none");
    let mut stdout = io::stdout().lock();
    writeln!(stdout, "accepted")?;
    writeln!(stdout, "Worker: {}", worker.worker_name)?;
    writeln!(stdout, "Repository: {repository}")?;
    Ok(())
}
