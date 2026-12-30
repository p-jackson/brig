use std::path::{Component, Path, PathBuf};
use std::{fs, io};

use brig_domain::{GitHubRepository, NewRepository, NewTask, RepositoryName, TaskKind};
use jiff::Timestamp;
use sqlx::sqlite::{SqliteConnection, SqliteExecutor};
use sqlx::types::Json;
use sqlx::{query, query_scalar};

use super::Store;
use super::changes::record_change;
use crate::checkout::Checkout;
use crate::{Change, ChangeError, Door, Repository, StoreError, Unknown};

const MOST_LINKS: u32 = 40;

impl Store {
    pub async fn add_repository(
        &self,
        repository: &NewRepository,
        checkout: &Checkout,
        at: Timestamp,
        door: Door,
    ) -> Result<(), ChangeError> {
        let mut transaction = self.begin_change().await?;
        if repository_id(&mut transaction, &repository.name)
            .await?
            .is_some()
        {
            return Err(ChangeError::RepositoryNameTaken(repository.name.clone()));
        }
        let others = repositories(&mut *transaction).await?;
        refuse_a_script_in_a_checkout(repository, checkout, &others)?;
        let name = repository.name.as_str();
        let kits = Json(&repository.kits);
        let github = checkout.github.as_ref();
        let github_owner = github.map(|github| &github.owner);
        let github_name = github.map(|github| &github.name);
        query!(
            "INSERT INTO repositories
                 (name, path, kits, setup_script, github_token_command, github_owner, github_name)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            name,
            checkout.path,
            kits,
            repository.setup_script,
            repository.github_token_command,
            github_owner,
            github_name
        )
        .execute(&mut *transaction)
        .await?;
        let change = Change::RepositoryAdded {
            name: name.into(),
            path: checkout.path.clone(),
        };
        record_change(&mut transaction, at, door, change).await?;
        transaction.commit().await?;
        Ok(())
    }

    pub async fn repositories(&self) -> Result<Vec<Repository>, StoreError> {
        repositories(&self.pool).await.map_err(StoreError::Read)
    }
}

pub async fn repository_id(
    connection: &mut SqliteConnection,
    name: &RepositoryName,
) -> Result<Option<i64>, sqlx::Error> {
    let name = name.as_str();
    query_scalar!(
        r#"SELECT id AS "id!" FROM repositories WHERE name = ?1"#,
        name
    )
    .fetch_optional(connection)
    .await
}

pub async fn repository_to_work_in(
    connection: &mut SqliteConnection,
    task: &NewTask,
) -> Result<Option<i64>, ChangeError> {
    let Some(name) = &task.repository else {
        return Ok(None);
    };
    let text = name.as_str();
    let repository = query!(
        r#"SELECT id AS "id!", github_owner IS NOT NULL AS "is_on_github!: bool"
           FROM repositories WHERE name = ?1"#,
        text
    )
    .fetch_optional(connection)
    .await?
    .ok_or_else(|| Unknown::Repository(name.clone()))?;
    if task.kind == TaskKind::PullRequest && !repository.is_on_github {
        return Err(ChangeError::RepositoryNotOnGitHub(name.clone()));
    }
    Ok(Some(repository.id))
}

async fn repositories(executor: impl SqliteExecutor<'_>) -> Result<Vec<Repository>, sqlx::Error> {
    query!(
        r#"SELECT name, path, kits AS "kits: Json<Vec<String>>", setup_script,
               github_token_command, github_owner, github_name
           FROM repositories ORDER BY name"#
    )
    .map(|row| Repository {
        name: row.name,
        path: row.path,
        kits: row.kits.0,
        setup_script: row.setup_script,
        github_token_command: row.github_token_command,
        github: row
            .github_owner
            .zip(row.github_name)
            .map(|(owner, name)| GitHubRepository { owner, name }),
    })
    .fetch_all(executor)
    .await
}

fn refuse_a_script_in_a_checkout(
    repository: &NewRepository,
    checkout: &Checkout,
    others: &[Repository],
) -> Result<(), ChangeError> {
    if let Some(script) = &repository.setup_script {
        let route = Route::to(script);
        if let Some(reason) = route.failure {
            return Err(ChangeError::NoSetupScript {
                script: script.clone(),
                reason,
            });
        }
        let checkouts = others.iter().map(|other| &other.path);
        if let Some(checkout) = checkouts
            .chain([&checkout.path])
            .find(|checkout| is_inside(&route.places, checkout))
        {
            return Err(ChangeError::SetupScriptInCheckout {
                script: script.clone(),
                checkout: checkout.clone(),
            });
        }
    }
    for other in others {
        if let Some(script) = &other.setup_script
            && is_inside(&Route::to(script).places, &checkout.path)
        {
            return Err(ChangeError::CheckoutHoldsSetupScript {
                repository: other.name.clone(),
                script: script.clone(),
            });
        }
    }
    Ok(())
}

fn is_inside(places: &[PathBuf], checkout: &str) -> bool {
    let registered = Path::new(checkout);
    let now = fs::canonicalize(registered);
    let now = now.as_deref().unwrap_or(registered);
    places.iter().any(|place| {
        [registered, now]
            .iter()
            .any(|top| place != top && place.starts_with(top))
    })
}

struct Route {
    places: Vec<PathBuf>,
    failure: Option<io::Error>,
}

impl Route {
    fn to(script: &str) -> Self {
        let mut route = Self {
            places: Vec::new(),
            failure: None,
        };
        let mut left = PathBuf::from(script);
        route.failure = route.follow(&mut left).err();
        if route.failure.is_some()
            && let Some(last) = route.places.last()
        {
            route.places.push(last.join(left));
        }
        route
    }

    fn follow(&mut self, left: &mut PathBuf) -> io::Result<()> {
        let mut here = PathBuf::from("/");
        let mut links = 0;
        loop {
            let mut steps = left.components();
            let Some(step) = steps.next() else {
                break;
            };
            let rest = steps.as_path().to_owned();
            match step {
                Component::Prefix(_) | Component::RootDir => here = PathBuf::from("/"),
                Component::CurDir => {}
                Component::ParentDir => {
                    here.pop();
                }
                Component::Normal(name) => {
                    let place = here.join(name);
                    self.places.push(place.clone());
                    left.clone_from(&rest);
                    if place.symlink_metadata()?.is_symlink() {
                        links += 1;
                        if links > MOST_LINKS {
                            return Err(io::Error::other("it goes through too many links"));
                        }
                        *left = fs::read_link(&place)?.join(rest);
                        continue;
                    }
                    here = place;
                }
            }
            *left = rest;
        }
        if here.is_file() {
            Ok(())
        } else {
            Err(io::Error::other("it is not a file"))
        }
    }
}
