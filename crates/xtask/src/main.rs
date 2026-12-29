mod board;
mod ci;
mod comments;
mod distribution;
mod exports;
mod offline_queries;
mod process;
mod tools;
mod worker_dependencies;
mod worker_program;

use std::path::Path;

use anyhow::{Context, Result};
use clap::Parser;

use crate::tools::Tools;

#[derive(Parser)]
#[command(name = "cargo xtask", bin_name = "cargo xtask")]
enum Task {
    #[command(about = "Run every check the repository has")]
    Ci,
    #[command(about = "Build brig and put the board's assets beside it")]
    Assets {
        #[arg(long, help = "Build with the release profile")]
        release: bool,
    },
    #[command(about = "Build one brig that carries everything it needs")]
    Build,
    #[command(about = "Build brig, copy it to ~/.local/bin and install the Lead's skills")]
    Install,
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
        Task::Assets { release } => {
            board::bundle_assets(&Tools::install_for_building(root)?, release)
        }
        Task::Build => {
            distribution::build(root, &Tools::install_for_building(root)?)?;
            Ok(())
        }
        Task::Ci => ci::run_checks(root),
        Task::Install => distribution::install(root, &Tools::install_for_building(root)?),
        Task::Prepare => offline_queries::write(root, &Tools::install(root)?),
    }
}
