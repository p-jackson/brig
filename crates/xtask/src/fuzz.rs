use std::ffi::OsStr;
use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::thread;

use anyhow::{Context, Result, anyhow, ensure};
use serde_json::Value;

use crate::process::{cargo, read, run};
use crate::tools::Tools;

const SECONDS_FOR_ONE_INPUT: u32 = 10;
const LEAST_SECONDS_IN_A_SHARE: u32 = 300;

#[derive(Clone, Copy)]
pub enum Time {
    ForEach(u32),
    SharedOut(u32),
}

impl Time {
    fn seconds_for_each(self, targets: usize, at_once: usize) -> Result<u32> {
        let total = match self {
            Self::ForEach(seconds) => return Ok(seconds),
            Self::SharedOut(total) => total,
        };
        let batches = u32::try_from(targets.div_ceil(at_once))?;
        let seconds = total
            .checked_div(batches)
            .context("there are no fuzz targets")?;
        ensure!(
            seconds >= LEAST_SECONDS_IN_A_SHARE,
            "{total} seconds are too few for {targets} fuzz targets, {at_once} at once: each would \
             run for {seconds} seconds, and under {LEAST_SECONDS_IN_A_SHARE} is not worth running. \
             Give them {} seconds or more in all, or more processors",
            u64::from(batches) * u64::from(LEAST_SECONDS_IN_A_SHARE)
        );
        Ok(seconds)
    }
}

pub fn check(root: &Path) -> Result<Vec<String>> {
    let directory = root.join("fuzz");
    let metadata: Value = serde_json::from_str(&read(
        cargo(root)
            .args(["metadata", "--format-version", "1", "--no-deps"])
            .arg("--manifest-path")
            .arg(directory.join("Cargo.toml")),
    )?)?;
    let declared: Vec<(&str, &Path)> = metadata
        .pointer("/packages/0/targets")
        .and_then(Value::as_array)
        .context("cargo did not list the fuzz targets")?
        .iter()
        .filter_map(|target| {
            let name = target.get("name")?.as_str()?;
            Some((name, Path::new(target.get("src_path")?.as_str()?)))
        })
        .collect();
    ensure!(!declared.is_empty(), "there are no fuzz targets");

    let mut problems = Vec::new();
    for (name, _) in &declared {
        let corpus = directory.join("corpus").join(name);
        if !fs::read_dir(&corpus).is_ok_and(|mut seeds| seeds.next().is_some()) {
            problems.push(format!("{name} has no corpus in {}", corpus.display()));
        }
    }
    for entry in fs::read_dir(directory.join("fuzz_targets"))? {
        let file = entry?.path();
        let is_target = file.extension() == Some(OsStr::new("rs"))
            && fs::read_to_string(&file)?.contains("fuzz_target!(");
        if is_target
            && !declared
                .iter()
                .any(|(_, path)| path.file_name() == file.file_name())
        {
            problems.push(format!(
                "{} has no [[bin]] in fuzz/Cargo.toml",
                file.display()
            ));
        }
    }
    problems.sort_unstable();
    ensure!(problems.is_empty(), "{}", problems.join("\n"));
    Ok(declared
        .into_iter()
        .map(|(name, _)| name.to_owned())
        .collect())
}

pub fn run_targets(root: &Path, only: Option<&str>, time: Time) -> Result<()> {
    let mut targets = check(root)?;
    if let Some(only) = only {
        let known = targets.join(", ");
        targets.retain(|target| target == only);
        ensure!(
            !targets.is_empty(),
            "there is no fuzz target {only}, only {known}"
        );
    }
    let at_once = thread::available_parallelism()?.get();
    let seconds = time.seconds_for_each(targets.len(), at_once)?;

    let directory = root.join("fuzz");
    let tools = Tools::install_for_fuzzing(root)?;
    run(on_nightly(&mut Command::new("rustup"), &directory).args(["toolchain", "install"]))?;
    run(cargo_fuzz(&tools, &directory).arg("build").args(only))?;

    eprintln!(
        "fuzz targets to run: {}, for {seconds} seconds each, {at_once} at once",
        targets.len()
    );
    let mut failed = Vec::new();
    for batch in targets.chunks(at_once) {
        failed.extend(run_batch(&tools, &directory, batch, seconds)?);
    }
    ensure!(failed.is_empty(), "fuzzing failed: {}", failed.join(", "));
    Ok(())
}

fn run_batch<'a>(
    tools: &Tools,
    directory: &Path,
    batch: &'a [String],
    seconds: u32,
) -> Result<Vec<&'a str>> {
    let passed: Vec<_> = thread::scope(|scope| {
        let runs: Vec<_> = batch
            .iter()
            .map(|target| scope.spawn(|| run_target(tools, directory, target, seconds)))
            .collect();
        runs.into_iter()
            .map(thread::ScopedJoinHandle::join)
            .collect()
    });
    let mut failed = Vec::new();
    for (target, passed) in batch.iter().zip(passed) {
        if !passed.map_err(|_| anyhow!("the thread that ran {target} panicked"))?? {
            failed.push(target.as_str());
        }
    }
    Ok(failed)
}

fn run_target(tools: &Tools, directory: &Path, target: &str, seconds: u32) -> Result<bool> {
    let found = directory.join("target/corpus").join(target);
    fs::create_dir_all(&found)?;
    let committed = directory.join("corpus").join(target);
    let output = cargo_fuzz(tools, directory)
        .args(["run", target])
        .args([found, committed])
        .arg("--")
        .arg(format!("-max_total_time={seconds}"))
        .arg(format!("-timeout={SECONDS_FOR_ONE_INPUT}"))
        .output()
        .with_context(|| format!("could not start {target}"))?;
    let log = String::from_utf8_lossy(&output.stderr);
    let summary = log.lines().find(|line| line.starts_with("Done "));
    match summary {
        Some(summary) if output.status.success() => {
            eprintln!("{target}: {summary}");
            Ok(true)
        }
        _ => {
            let input = match failing_input(&log) {
                Some(path) => how_to_keep(target, &path)
                    .unwrap_or_else(|error| format!("its input could not be printed: {error:#}")),
                None => "it left no input".to_owned(),
            };
            eprintln!(
                "{log}\n{target}: failed with {}\n{target}: {input}",
                output.status
            );
            Ok(false)
        }
    }
}

fn failing_input(log: &str) -> Option<PathBuf> {
    log.lines()
        .filter_map(|line| line.split_once("Test unit written to "))
        .next_back()
        .map(|(_, path)| PathBuf::from(path.trim_end()))
}

fn how_to_keep(target: &str, input: &Path) -> Result<String> {
    let name = input.file_name().context("the input has no name")?;
    let encoded = read(Command::new("base64").stdin(File::open(input)?))?;
    let encoded: String = encoded.split_whitespace().collect();
    Ok(format!(
        "to add the input that failed to its corpus, run this at the root of the repository:\n\
         echo '{encoded}' | base64 --decode > fuzz/corpus/{target}/{}",
        name.display()
    ))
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
    use tempfile::TempDir;

    use super::*;

    const WEEKLY: Time = Time::SharedOut(5400);

    fn repository(files: &[(&str, &str)]) -> TempDir {
        let directory = TempDir::new().unwrap();
        let manifest = "[package]\nname = \"fuzz\"\nedition = \"2024\"\n\n[workspace]\n\n\
                        [[bin]]\nname = \"declared\"\npath = \"fuzz_targets/declared.rs\"\n";
        let always = [
            ("Cargo.toml", manifest),
            ("fuzz_targets/declared.rs", "fuzz_target!(|_| {});"),
            ("fuzz_targets/shared.rs", "pub fn shared() {}"),
        ];
        for (file, text) in always.iter().chain(files) {
            let path = directory.path().join("fuzz").join(file);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, text).unwrap();
        }
        directory
    }

    fn refusal(files: &[(&str, &str)]) -> String {
        check(repository(files).path()).unwrap_err().to_string()
    }

    #[test]
    fn the_fuzz_crate_has_the_lints_of_the_workspace() {
        let lints = |manifest: &'static str| manifest.split_once("[workspace.lints.").unwrap().1;
        assert_eq!(
            lints(include_str!("../../../fuzz/Cargo.toml")),
            lints(include_str!("../../../Cargo.toml"))
        );
    }

    #[test]
    fn fewer_targets_than_processors_each_get_the_whole_time() {
        assert_eq!(WEEKLY.seconds_for_each(3, 4).unwrap(), 5400);
        assert_eq!(WEEKLY.seconds_for_each(4, 4).unwrap(), 5400);
    }

    #[test]
    fn a_batch_that_is_not_full_takes_as_long_as_a_full_one() {
        assert_eq!(WEEKLY.seconds_for_each(5, 4).unwrap(), 2700);
        assert_eq!(WEEKLY.seconds_for_each(21, 4).unwrap(), 900);
        assert_eq!(WEEKLY.seconds_for_each(24, 4).unwrap(), 900);
    }

    #[test]
    fn more_targets_get_shorter_shares_within_the_same_total() {
        for targets in 1..=72 {
            let seconds = WEEKLY.seconds_for_each(targets, 4).unwrap();
            let batches = u32::try_from(targets.div_ceil(4)).unwrap();
            assert!(seconds * batches <= 5400, "{targets}");
            assert!(seconds >= LEAST_SECONDS_IN_A_SHARE, "{targets}");
        }
    }

    #[test]
    fn a_share_that_is_too_short_is_refused() {
        let error = WEEKLY.seconds_for_each(73, 4).unwrap_err().to_string();
        assert!(error.contains("each would run for 284 seconds"), "{error}");
        assert!(error.contains("Give them 5700 seconds"), "{error}");
    }

    #[test]
    fn a_time_for_each_target_is_not_shared_out() {
        assert_eq!(Time::ForEach(5).seconds_for_each(73, 4).unwrap(), 5);
    }

    #[test]
    fn a_target_with_its_bin_and_a_corpus_is_listed() {
        let repository = repository(&[("corpus/declared/seed", "")]);
        assert_eq!(check(repository.path()).unwrap(), ["declared"]);
    }

    #[test]
    fn a_target_without_a_corpus_is_refused() {
        let error = refusal(&[]);
        assert!(error.contains("declared has no corpus"), "{error}");
    }

    #[test]
    fn a_target_without_its_bin_is_refused() {
        let error = refusal(&[
            ("corpus/declared/seed", ""),
            ("fuzz_targets/forgotten.rs", "fuzz_target!(|_| {});"),
        ]);
        assert!(error.contains("forgotten.rs has no [[bin]]"), "{error}");
        assert!(!error.contains("shared.rs"), "{error}");
    }

    #[test]
    fn the_input_that_failed_is_the_last_one_written() {
        let log = "artifact_prefix='/a/'; Test unit written to /a/slow-unit-1\n\
                   artifact_prefix='/a/'; Test unit written to /a/crash-2\nBase64: AA==\n";
        assert_eq!(failing_input(log), Some(PathBuf::from("/a/crash-2")));
        assert_eq!(failing_input("Done 1 runs in 1 second(s)"), None);
    }

    #[test]
    fn what_is_printed_for_an_input_makes_the_same_file_again() {
        let repository = repository(&[("corpus/declared/seed", "")]);
        let input = repository.path().join("crash-1");
        let bytes: Vec<u8> = (0..=255).cycle().take(5000).collect();
        fs::write(&input, &bytes).unwrap();
        let printed = how_to_keep("declared", &input).unwrap();
        let command = printed.lines().last().unwrap();
        run(Command::new("sh")
            .args(["-c", command])
            .current_dir(repository.path()))
        .unwrap();
        let kept = repository.path().join("fuzz/corpus/declared/crash-1");
        assert_eq!(fs::read(kept).unwrap(), bytes);
    }
}
