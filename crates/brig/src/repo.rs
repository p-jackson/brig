use std::io::{self, Write};
use std::path::{self, Path, PathBuf};

use anyhow::{Context, Result};
use brig_coordinator::Paths;
use brig_proto::host::edit_repository_request::{NewGithubTokenCommand, NewSetupScript};
use brig_proto::host::{
    self, AddRepositoryRequest, CheckRepositoryRequest, EditRepositoryRequest, Kits,
    ListRepositoriesRequest, RemoveRepositoryRequest,
};
use clap::Args;
use serde::Serialize;

use crate::client::{CallError, GIT_CALL_LIMIT, call, call_within, new_value};
use crate::github_token;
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
    #[arg(
        help = "A program to run once for each new Worker, kept outside every checkout: it is told \
                BRIG_WORKER_NAME, BRIG_SANDBOX_NAME, BRIG_REPOSITORY_NAME and BRIG_CLONE_PATH"
    )]
    setup: Option<PathBuf>,
    #[arg(long, value_name = "COMMAND")]
    #[arg(help = "A command that prints its GitHub token")]
    github_token_command: Option<String>,
}

#[derive(Args)]
#[group(id = "registered", required = true, multiple = true)]
pub struct Edit {
    #[arg(long, value_name = "PATH")]
    #[arg(help = "Its new checkout, or the one it has to read its `origin` again")]
    path: Option<PathBuf>,
    #[arg(long = "kit", value_name = "REF")]
    #[arg(help = "A kit its new Workers get, in place of all it has; repeatable")]
    kits: Vec<String>,
    #[arg(long, conflicts_with = "kits", help = "Take all its kits away")]
    no_kits: bool,
    #[arg(long, value_name = "SCRIPT")]
    #[arg(help = "Its new setup script, kept outside every checkout")]
    setup: Option<PathBuf>,
    #[arg(long, conflicts_with = "setup", help = "Take its setup script away")]
    no_setup: bool,
    #[arg(long, value_name = "COMMAND")]
    #[arg(help = "The new command that prints its GitHub token")]
    github_token_command: Option<String>,
    #[arg(long, conflicts_with = "github_token_command")]
    #[arg(help = "Take its GitHub token command away")]
    no_github_token_command: bool,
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
        kits: kits_from_anywhere(repository.kits)?,
        setup_script: repository.setup.as_deref().map(from_the_root).transpose()?,
        github_token_command: repository.github_token_command,
    };
    call_within(GIT_CALL_LIMIT, paths, async |client| {
        client.add_repository(request).await
    })?;
    Ok(())
}

pub fn edit(paths: &Paths, name: &str, edit: Edit) -> Result<()> {
    let has_new_kits = edit.no_kits || !edit.kits.is_empty();
    let kits = kits_from_anywhere(edit.kits)?;
    let gives_a_command = edit.no_github_token_command || edit.github_token_command.is_some();
    let command_before = if gives_a_command {
        find(paths, name)?.and_then(|repository| repository.github_token_command)
    } else {
        None
    };
    let request = EditRepositoryRequest {
        name: name.into(),
        path: edit.path.as_deref().map(from_the_root).transpose()?,
        kits: has_new_kits.then_some(Kits { kits }),
        new_setup_script: new_value(
            edit.setup.as_deref().map(from_the_root).transpose()?,
            NewSetupScript::SetupScript,
            edit.no_setup,
            NewSetupScript::NoSetupScript,
        ),
        new_github_token_command: new_value(
            edit.github_token_command,
            NewGithubTokenCommand::GithubTokenCommand,
            edit.no_github_token_command,
            NewGithubTokenCommand::NoGithubTokenCommand,
        ),
        watched_path_edit: None,
    };
    call_within(GIT_CALL_LIMIT, paths, async |client| {
        client.edit_repository(request).await
    })?;
    if gives_a_command {
        let edited = registered(paths, name)?;
        if edited.github_token_command != command_before {
            github_token::refresh_for_each_worker(paths, &edited)
                .with_context(|| format!("the Repository {name} is edited"))?;
        }
    }
    Ok(())
}

pub fn remove(paths: &Paths, name: String) -> Result<()> {
    let request = RemoveRepositoryRequest { name };
    call(paths, async |client| {
        client.remove_repository(request).await
    })?;
    Ok(())
}

pub fn check_checkout(paths: &Paths, name: &str) -> Result<(), CallError> {
    let request = CheckRepositoryRequest { name: name.into() };
    call_within(GIT_CALL_LIMIT, paths, async |client| {
        client.check_repository(request).await
    })
    .map(|_| ())
}

pub fn registered(paths: &Paths, name: &str) -> Result<host::Repository> {
    find(paths, name)?.with_context(|| format!("there is no Repository named `{name}`"))
}

fn find(paths: &Paths, name: &str) -> Result<Option<host::Repository>, CallError> {
    let answer = call(paths, async |client| {
        client.list_repositories(ListRepositoriesRequest {}).await
    })?;
    let mut repositories = answer.repositories.into_iter();
    Ok(repositories.find(|repository| repository.name == name))
}

pub fn check(paths: &Paths, name: &str) -> Result<()> {
    check_checkout(paths, name)?;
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

pub fn kits_from_anywhere(kits: Vec<String>) -> Result<Vec<String>> {
    kits.into_iter().map(kit_from_anywhere).collect()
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
