use std::io::{self, Write};
use std::path::{self, Path, PathBuf};

use anyhow::{Context, Result};
use brig_coordinator::Paths;
use brig_proto::host::{
    self, AddRepositoryRequest, CheckRepositoryRequest, ListRepositoriesRequest,
};
use clap::Args;
use serde::Serialize;

use crate::client::{GIT_CALL_LIMIT, call, call_within};
use crate::output::print_json;

#[derive(Args)]
pub struct Add {
    #[arg(help = "The short name it gets")]
    name: String,
    #[arg(help = "A clean checkout made for Brig, that nobody works in")]
    path: PathBuf,
    #[arg(long = "kit", value_name = "REF")]
    #[arg(help = "A kit its Workers get, as `sbx` takes it; repeatable")]
    kits: Vec<String>,
    #[arg(long, value_name = "SCRIPT")]
    #[arg(help = "A program to run once for each new Worker, kept outside every checkout")]
    setup: Option<PathBuf>,
    #[arg(long, value_name = "COMMAND")]
    #[arg(help = "A command that prints its GitHub token")]
    github_token_command: Option<String>,
}

#[derive(Serialize)]
struct Report {
    repositories: Vec<Repository>,
}

#[derive(Serialize)]
struct Repository {
    name: String,
    path: String,
    kits: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    setup_script: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    github_token_command: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    github: Option<GitHubRepository>,
}

#[derive(Serialize)]
struct GitHubRepository {
    owner: String,
    name: String,
}

pub fn add(paths: &Paths, repository: Add) -> Result<()> {
    let request = AddRepositoryRequest {
        name: repository.name,
        path: from_the_root(&repository.path)?,
        kits: repository
            .kits
            .into_iter()
            .map(kit_from_anywhere)
            .collect::<Result<_>>()?,
        setup_script: repository.setup.as_deref().map(from_the_root).transpose()?,
        github_token_command: repository.github_token_command,
    };
    call_within(GIT_CALL_LIMIT, paths, async |client| {
        client.add_repository(request).await
    })?;
    Ok(())
}

pub fn check(paths: &Paths, name: &str) -> Result<()> {
    let request = CheckRepositoryRequest { name: name.into() };
    call_within(GIT_CALL_LIMIT, paths, async |client| {
        client.check_repository(request).await
    })?;
    writeln!(io::stdout(), "The checkout of {name} is clean")?;
    Ok(())
}

pub fn list(paths: &Paths, json: bool) -> Result<()> {
    let answer = call(paths, async |client| {
        client.list_repositories(ListRepositoriesRequest {}).await
    })?;
    let repositories = answer.repositories.into_iter().map(Into::into).collect();
    let report = Report { repositories };
    if json {
        return print_json(&report);
    }
    let mut stdout = io::stdout().lock();
    for repository in report.repositories {
        writeln!(stdout, "{}", repository.name)?;
        writeln!(stdout, "  Path: {}", repository.path)?;
        match repository.github {
            Some(GitHubRepository { owner, name }) => {
                writeln!(stdout, "  On github.com: {owner}/{name}")?;
            }
            None => writeln!(stdout, "  On github.com: no")?,
        }
        for kit in repository.kits {
            writeln!(stdout, "  Kit: {kit}")?;
        }
        if let Some(script) = repository.setup_script {
            writeln!(stdout, "  Setup script: {script}")?;
        }
        if let Some(command) = repository.github_token_command {
            writeln!(stdout, "  GitHub token command: {command}")?;
        }
    }
    Ok(())
}

fn from_the_root(path: &Path) -> Result<String> {
    let absolute = path::absolute(path)
        .with_context(|| format!("could not use the path {:?}", path.display()))?;
    absolute
        .into_os_string()
        .into_string()
        .map_err(|path| anyhow::anyhow!("the path {} is not UTF-8", path.display()))
}

fn kit_from_anywhere(kit: String) -> Result<String> {
    let is_relative = matches!(kit.split('/').next(), Some("." | ".."));
    if is_relative {
        from_the_root(Path::new(&kit))
    } else {
        Ok(kit)
    }
}

impl From<host::Repository> for Repository {
    fn from(repository: host::Repository) -> Self {
        Self {
            name: repository.name,
            path: repository.path,
            kits: repository.kits,
            setup_script: repository.setup_script,
            github_token_command: repository.github_token_command,
            github: repository.github.map(|github| GitHubRepository {
                owner: github.owner,
                name: github.name,
            }),
        }
    }
}
