use std::io::{self, Write};

use anyhow::{Result, anyhow};
use brig_coordinator::Paths;
use brig_proto::host::edit_repository_request::WatchedPathEdit;
use brig_proto::host::{self, EditRepositoryRequest, ListRepositoriesRequest};
use clap::Args;
use serde::Serialize;

use crate::client::call;
use crate::output::print_json;

#[derive(Args)]
pub struct Named {
    #[arg(help = "The name of the Repository")]
    repo: String,
    #[arg(help = "The pattern, in quotes to keep the shell from reading it")]
    pattern: String,
}

#[derive(Serialize)]
struct Report {
    defaults: Vec<DefaultPath>,
    own: Vec<Own>,
}

#[derive(Serialize)]
struct DefaultPath {
    pattern: String,
    label: String,
    is_on: bool,
}

#[derive(Serialize)]
struct Own {
    pattern: String,
    label: String,
}

pub fn add(paths: &Paths, path: Named, label: String) -> Result<()> {
    let Named { repo, pattern } = path;
    let path = host::WatchedPath { pattern, label };
    edit(paths, repo, WatchedPathEdit::Add(path))
}

pub fn remove(paths: &Paths, path: Named) -> Result<()> {
    edit(paths, path.repo, WatchedPathEdit::Remove(path.pattern))
}

pub fn switch_off(paths: &Paths, path: Named) -> Result<()> {
    edit(paths, path.repo, WatchedPathEdit::SwitchOff(path.pattern))
}

pub fn switch_on(paths: &Paths, path: Named) -> Result<()> {
    edit(paths, path.repo, WatchedPathEdit::SwitchOn(path.pattern))
}

fn edit(paths: &Paths, name: String, edit: WatchedPathEdit) -> Result<()> {
    let request = EditRepositoryRequest {
        name,
        watched_path_edit: Some(edit),
        ..Default::default()
    };
    call(paths, async |client| client.edit_repository(request).await)?;
    Ok(())
}

pub fn list(paths: &Paths, repo: &str, json: bool) -> Result<()> {
    let answer = call(paths, async |client| {
        client.list_repositories(ListRepositoriesRequest {}).await
    })?;
    let repository = answer
        .repositories
        .into_iter()
        .find(|repository| repository.name == repo)
        .ok_or_else(|| anyhow!("there is no Repository named `{repo}`"))?;
    let report = Report::from(repository);
    if json {
        return print_json(&report);
    }
    let mut stdout = io::stdout().lock();
    writeln!(stdout, "Defaults")?;
    for path in report.defaults {
        let state = if path.is_on { "on" } else { "off" };
        writeln!(stdout, "  {state:<3}  {}  ({})", path.pattern, path.label)?;
    }
    writeln!(stdout, "Added to {repo}")?;
    if report.own.is_empty() {
        writeln!(stdout, "  none")?;
    }
    for path in report.own {
        writeln!(stdout, "  {}  ({})", path.pattern, path.label)?;
    }
    Ok(())
}

impl From<host::Repository> for Report {
    fn from(repository: host::Repository) -> Self {
        let defaults = repository.default_watched_paths.into_iter();
        let own = repository.watched_paths.into_iter();
        Self {
            defaults: defaults
                .map(|path| DefaultPath {
                    pattern: path.pattern,
                    label: path.label,
                    is_on: path.is_on,
                })
                .collect(),
            own: own
                .map(|path| Own {
                    pattern: path.pattern,
                    label: path.label,
                })
                .collect(),
        }
    }
}
