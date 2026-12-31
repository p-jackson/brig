use std::io::{self, Write};

use anyhow::{Context, Result, bail};
use brig_coordinator::Paths;
use brig_proto::host::{ListWorkersRequest, Repository, WorkerStanding};

use crate::client::call;
use crate::output::warn;
use crate::repo;
use crate::sbx::Sandbox;

pub fn command_of(repository: &Repository) -> Option<&str> {
    repository.github.as_ref()?;
    repository.github_token_command.as_deref()
}

pub fn refresh(paths: &Paths, name: &str) -> Result<()> {
    let workers = refresh_for_each_worker(paths, &repo::registered(paths, name)?)?;
    if workers == 0 {
        writeln!(io::stdout(), "The Repository {name} has no Workers")?;
    }
    Ok(())
}

pub fn refresh_for_each_worker(paths: &Paths, repository: &Repository) -> Result<usize> {
    let answer = call(paths, async |client| {
        client.list_workers(ListWorkersRequest {}).await
    })?;
    let workers: Vec<String> = answer
        .workers
        .into_iter()
        .filter(|worker| worker.standing() != WorkerStanding::Removed)
        .filter(|worker| worker.repository.as_ref() == Some(&repository.name))
        .map(|worker| worker.name)
        .collect();
    let command = command_of(repository);
    let mut failed = Vec::new();
    for worker in &workers {
        match refresh_for(&Sandbox::of_worker(worker), command) {
            Ok(Refreshed::NoSandbox) => warn(&format!(
                "the Worker {worker} has no Sandbox to give a GitHub token to"
            )),
            Ok(Refreshed::ItsSandbox) if command.is_some() => {
                writeln!(io::stdout(), "Stored the GitHub token of {worker} again")?;
            }
            Ok(Refreshed::ItsSandbox) => writeln!(io::stdout(), "{worker} has no GitHub token")?,
            Err(error) => {
                warn(&format!("{worker}: {error:#}"));
                failed.push(worker.as_str());
            }
        }
    }
    if !failed.is_empty() {
        bail!(
            "the GitHub token was not refreshed for {}: run `brig repo refresh-token {}` to try \
             again",
            failed.join(", "),
            repository.name
        );
    }
    Ok(workers.len())
}

enum Refreshed {
    ItsSandbox,
    NoSandbox,
}

fn refresh_for(sandbox: &Sandbox, command: Option<&str>) -> Result<Refreshed> {
    if !sandbox.exists()? {
        return Ok(Refreshed::NoSandbox);
    }
    sandbox
        .remove_github_token()
        .context("the old GitHub token could not be removed")?;
    if let Some(command) = command {
        sandbox
            .set_github_token(command)
            .context("it has no GitHub token of its own now, because storing it failed")?;
    }
    Ok(Refreshed::ItsSandbox)
}
