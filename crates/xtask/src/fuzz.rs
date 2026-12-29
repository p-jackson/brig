use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::thread;

use anyhow::{Context, Result, anyhow, ensure};

use crate::process::{read, run};
use crate::tools::Tools;

const SECONDS_FOR_ONE_INPUT: u32 = 10;

pub fn run_targets(root: &Path, tools: &Tools, seconds: u32) -> Result<()> {
    let directory = root.join("fuzz");
    run(on_nightly(&mut Command::new("rustup"), &directory).args(["toolchain", "install"]))?;
    run(cargo_fuzz(tools, &directory).arg("build"))?;
    let listed = read(cargo_fuzz(tools, &directory).arg("list"))?;
    let targets: Vec<&str> = listed.lines().collect();
    ensure!(!targets.is_empty(), "there are no fuzz targets");
    let at_once = thread::available_parallelism()?.get();
    let mut failed = Vec::new();
    for batch in targets.chunks(at_once) {
        failed.extend(run_batch(tools, &directory, batch, seconds)?);
    }
    ensure!(failed.is_empty(), "fuzzing failed: {}", failed.join(", "));
    Ok(())
}

fn run_batch<'a>(
    tools: &Tools,
    directory: &Path,
    batch: &[&'a str],
    seconds: u32,
) -> Result<Vec<&'a str>> {
    let mut commands = Vec::new();
    for target in batch {
        commands.push(target_run(tools, directory, target, seconds)?);
    }
    let outputs: Vec<_> = thread::scope(|scope| {
        let runs: Vec<_> = commands
            .iter_mut()
            .map(|command| scope.spawn(|| command.output()))
            .collect();
        runs.into_iter()
            .map(thread::ScopedJoinHandle::join)
            .collect()
    });
    let mut failed = Vec::new();
    for (target, output) in batch.iter().zip(outputs) {
        let output = output
            .map_err(|_| anyhow!("the thread that ran {target} panicked"))?
            .with_context(|| format!("could not start {target}"))?;
        let log = String::from_utf8_lossy(&output.stderr);
        let summary = log.lines().find(|line| line.starts_with("Done "));
        match summary {
            Some(summary) if output.status.success() => eprintln!("{target}: {summary}"),
            _ => {
                eprintln!("{log}\n{target}: failed with {}", output.status);
                failed.push(*target);
            }
        }
    }
    Ok(failed)
}

fn target_run(tools: &Tools, directory: &Path, target: &str, seconds: u32) -> Result<Command> {
    let found = directory.join("target/corpus").join(target);
    fs::create_dir_all(&found)?;
    let committed: PathBuf = directory.join("corpus").join(target);
    ensure!(
        committed.is_dir(),
        "{target} has no corpus in {}",
        committed.display()
    );
    let mut command = cargo_fuzz(tools, directory);
    command
        .args(["run", target])
        .args([found, committed])
        .arg("--")
        .arg(format!("-max_total_time={seconds}"))
        .arg(format!("-timeout={SECONDS_FOR_ONE_INPUT}"));
    Ok(command)
}

fn cargo_fuzz(tools: &Tools, directory: &Path) -> Command {
    let mut command = tools.cargo_fuzz();
    on_nightly(&mut command, directory).arg("fuzz");
    command
}

fn on_nightly<'a>(command: &'a mut Command, directory: &Path) -> &'a mut Command {
    command
        .current_dir(directory)
        .env_remove("CARGO")
        .env_remove("RUSTUP_TOOLCHAIN")
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_fuzz_crate_has_the_lints_of_the_workspace() {
        let lints = |manifest: &'static str| manifest.split_once("[workspace.lints.").unwrap().1;
        assert_eq!(
            lints(include_str!("../../../fuzz/Cargo.toml")),
            lints(include_str!("../../../Cargo.toml"))
        );
    }
}
