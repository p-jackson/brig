use std::io::{self, Write};
use std::process::{Command, Stdio};

use anyhow::{Context, Result, bail};
use brig_coordinator::Paths;
use brig_proto::host::{ListWorkersRequest, Repository, WorkerStanding};

use crate::client::call;
use crate::output::warn;
use crate::repo;
use crate::sbx::{SSH_AGENT, Sandbox};

const PRINTS_SOMETHING: &str = r#"token=$(sh -c "$1") && [ -n "$token" ]"#;

pub fn command_of(repository: &Repository) -> Option<&str> {
    repository.github.as_ref()?;
    repository.github_token_command.as_deref()
}

pub fn refresh(paths: &Paths, name: &str) -> Result<()> {
    if refresh_for_each_worker(paths, name)? == 0 {
        writeln!(io::stdout(), "The Repository {name} has no Workers")?;
    }
    Ok(())
}

pub fn refresh_for_each_worker(paths: &Paths, name: &str) -> Result<usize> {
    let repository = repo::registered(paths, name)?;
    let answer = call(paths, async |client| {
        client.list_workers(ListWorkersRequest {}).await
    })?;
    let workers: Vec<String> = answer
        .workers
        .into_iter()
        .filter(|worker| worker.standing() != WorkerStanding::Removed)
        .filter(|worker| worker.repository.as_deref() == Some(name))
        .map(|worker| worker.name)
        .collect();
    let mut waiting = Vec::new();
    for worker in &workers {
        let sandbox = Sandbox::of_worker(worker);
        if sandbox.exists()? {
            waiting.push((worker.as_str(), sandbox));
        } else {
            warn(&format!(
                "the Worker {worker} has no Sandbox to give a GitHub token to: if it is still \
                 being made, run `brig repo refresh-token {name}` once it is"
            ));
        }
    }
    let command = command_of(&repository);
    if let Some(command) = command.filter(|_| !waiting.is_empty()) {
        check(command).context("every Worker keeps the GitHub token it has")?;
    }
    let mut failed = Vec::new();
    let mut waiting = waiting.into_iter();
    while let Some((worker, sandbox)) = waiting.next() {
        if let Err(error) = sandbox.remove_github_token() {
            warn(&format!(
                "the old GitHub token of {worker} could not be removed: {error:#}"
            ));
            failed.push(worker);
            continue;
        }
        let Some(command) = command else {
            writeln!(
                io::stdout(),
                "{worker} has no GitHub token of its own any more"
            )?;
            continue;
        };
        if let Err(error) = sandbox.set_github_token(command) {
            warn(&format!(
                "{worker} has no GitHub token of its own now, because storing it failed: {error:#}"
            ));
            failed.push(worker);
            failed.extend(waiting.map(|(worker, _)| worker));
            break;
        }
        writeln!(io::stdout(), "Stored the GitHub token of {worker} again")?;
    }
    if !failed.is_empty() {
        bail!(
            "the GitHub token was not refreshed for {}",
            failed.join(", ")
        );
    }
    Ok(workers.len())
}

fn check(command: &str) -> Result<()> {
    let status = Command::new("sh")
        .args(["-c", PRINTS_SOMETHING, "sh", command])
        .current_dir("/")
        .env_remove(SSH_AGENT)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .context("could not start `sh`")?;
    if status.success() {
        Ok(())
    } else {
        bail!(
            "the GitHub token command failed or printed nothing ({status}): run it yourself to see \
             why"
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_token_command_has_to_succeed_and_print_something() {
        for command in ["echo a", "printf '%s' \"it's $((1 + 1))\""] {
            check(command).unwrap();
        }
        for command in [
            "exit 3",
            "true",
            "echo a; exit 1",
            "/nowhere",
            "false | cat",
        ] {
            assert!(check(command).is_err(), "{command}");
        }
        let error = format!(
            "{:#}",
            check("echo hunter2; echo hunter3 >&2; exit 1").unwrap_err()
        );
        assert!(!error.contains("hunter"), "{error}");
    }
}
