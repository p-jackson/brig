use std::path::Path;
use std::process::Command;

use anyhow::Result;

use crate::process::{cargo, run};
use crate::tools::Tools;

pub fn bundle_assets(tools: &Tools, release: bool) -> Result<()> {
    run(tools
        .topcoat()
        .args(["asset", "bundle", "--package", "brig", "--bin", "brig"])
        .args(release.then_some("--release")))
}

pub fn install_packages(root: &Path) -> Result<()> {
    run(npm(root).args(["ci", "--no-audit", "--no-fund"]))?;
    run(npm(root).args([
        "exec",
        "--",
        "playwright",
        "install",
        "--only-shell",
        "chromium",
    ]))
}

pub fn lint(root: &Path) -> Result<()> {
    run(npm(root).args(["run", "lint"]))
}

pub fn test(root: &Path) -> Result<()> {
    run(cargo(root).args(["build", "--locked", "--package", "brig-testkit", "--bins"]))?;
    run(npm(root).args(["test"]))
}

fn npm(root: &Path) -> Command {
    let mut command = Command::new("npm");
    command
        .current_dir(root.join("board-tests"))
        .env("PLAYWRIGHT_BROWSERS_PATH", root.join(".tools/playwright"));
    command
}
