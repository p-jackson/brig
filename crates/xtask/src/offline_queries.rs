use std::env;
use std::fs;
use std::path::Path;

use anyhow::Result;

use crate::process::run;
use crate::tools::Tools;

const DIRECTORY: &str = "target/sqlx";
const DATABASE_URL: &str = "sqlite://target/sqlx/brig.db";
const MIGRATIONS: &str = "crates/brig-coordinator/migrations";

pub fn check(root: &Path, tools: &Tools) -> Result<()> {
    prepare(root, tools, &["--check"])
}

pub fn write(root: &Path, tools: &Tools) -> Result<()> {
    prepare(root, tools, &[])
}

fn prepare(root: &Path, tools: &Tools, mode: &[&str]) -> Result<()> {
    fs::create_dir_all(root.join(DIRECTORY))?;
    let cargo = env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
    run(tools
        .cargo_sqlx()
        .args(["sqlx", "database", "reset", "-y", "--source", MIGRATIONS])
        .env("DATABASE_URL", DATABASE_URL))?;
    run(tools
        .cargo_sqlx()
        .args(["sqlx", "prepare", "--workspace"])
        .args(mode)
        .args(["--", "--locked"])
        .env("CARGO", cargo)
        .env("DATABASE_URL", DATABASE_URL))
}
