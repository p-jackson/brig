use std::path::Path;

use anyhow::{Context, Result};

use crate::board;
use crate::comments;
use crate::distribution;
use crate::fuzz;
use crate::offline_queries;
use crate::process::{cargo, run};
use crate::supply_chain;
use crate::tools::Tools;
use crate::worker_dependencies;

pub const FUZZ_SECONDS: u32 = 60;
const FUZZ_MANIFEST: [&str; 2] = ["--manifest-path", "fuzz/Cargo.toml"];

pub fn run_checks(root: &Path) -> Result<()> {
    let tools = step("tools", || Tools::install(root))?;
    step("format", || {
        run(cargo(root).args(["fmt", "--all", "--check"]))?;
        run(cargo(root).args(["fmt", "--check"]).args(FUZZ_MANIFEST))
    })?;
    step("comment", || comments::check(root))?;
    step("spelling", || run(&mut tools.typos()))?;
    step("offline queries", || offline_queries::check(root, &tools))?;
    step("lints", || {
        run(cargo(root)
            .args(["clippy", "--locked", "--workspace", "--all-targets"])
            .arg("--keep-going")
            .env("CARGO_BUILD_WARNINGS", "deny"))?;
        run(cargo(root)
            .args(["clippy", "--locked", "--all-targets", "--keep-going"])
            .args(FUZZ_MANIFEST)
            .env("CARGO_BUILD_WARNINGS", "deny"))
    })?;
    step("supply chain", || supply_chain::check(&tools, "all"))?;
    step("brig-worker dependencies", || {
        worker_dependencies::check(root)
    })?;
    step("board assets", || board::bundle_assets(&tools, false))?;
    let built = step("one-file build", || distribution::build(root, &tools))?;
    step("board test packages", || board::install_packages(root))?;
    step("board test lints", || board::lint(root))?;
    step("tests", || {
        run(tools
            .cargo_nextest()
            .args(["nextest", "run", "--locked", "--workspace"]))
    })?;
    step("one-file test", || {
        run(tools
            .cargo_nextest()
            .args(["nextest", "run", "--locked", "--workspace"])
            .args(["--run-ignored", "only"])
            .args(["--filterset", "package(brig) & test(/^one_file::/)"])
            .env("BRIG_BUILT", built))
    })?;
    step("board tests", || board::test(root))?;
    step("fuzzing", || fuzz::run_targets(root, &tools, FUZZ_SECONDS))?;
    eprintln!("==> every check passed");
    Ok(())
}

fn step<T>(name: &str, action: impl FnOnce() -> Result<T>) -> Result<T> {
    eprintln!("==> {name}");
    action().with_context(|| format!("the {name} check failed"))
}
