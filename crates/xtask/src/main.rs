mod ci;
mod comments;
mod exports;
mod offline_queries;
mod process;
mod tools;
mod worker_dependencies;

use std::path::Path;

use anyhow::{Context, Result};
use clap::Parser;

use crate::tools::Tools;

#[derive(Parser)]
#[command(name = "cargo xtask", bin_name = "cargo xtask")]
enum Task {
    #[command(about = "Run every check the repository has")]
    Ci,
    #[command(about = "Write .sqlx again after a query or a migration has changed")]
    Prepare,
}

fn main() -> Result<()> {
    let task = Task::parse();
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(2)
        .context("xtask is not two directories below the repository root")?;
    match task {
        Task::Ci => ci::run_checks(root),
        Task::Prepare => offline_queries::write(root, &Tools::install(root)?),
    }
}
