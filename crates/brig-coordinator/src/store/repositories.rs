use std::path::{Component, Path, PathBuf};
use std::{fs, io};

use brig_domain::{
    GitHubRepository, MOST_WATCHED_PATHS, NewRepository, NewValue, RepositoryEdit, RepositoryName,
    TaskId, TaskKind, WatchedPath, WatchedPathEdit, WatchedPaths,
};
use jiff::Timestamp;
use sqlx::sqlite::{SqliteConnection, SqliteExecutor};
use sqlx::types::Json;
use sqlx::{query, query_scalar};

use super::Store;
use super::changes::record_change;
use crate::checkout::Checkout;
use crate::{
    Change, ChangeError, Door, EditedRepository, Repository, SetupScriptError, StoreError, Unknown,
};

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
        let script = repository.setup_script.as_deref();
        refuse_a_script_in_a_checkout(script, Some(&checkout.path), &others)?;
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

    pub async fn edit_repository(
        &self,
        edit: &RepositoryEdit,
        checkout: Option<&Checkout>,
        at: Timestamp,
        door: Door,
    ) -> Result<(), ChangeError> {
        let mut transaction = self.begin_change().await?;
        let name = edit.name.as_str();
        let id = known_repository_id(&mut transaction, &edit.name).await?;
        let mut registered = repositories(&mut *transaction).await?;
        let its_place = registered.iter().position(|each| each.name == name);
        let its_place = its_place.ok_or_else(|| Unknown::Repository(edit.name.clone()))?;
        let before = registered.remove(its_place);
        let mut after = before.clone();
        if let Some(checkout) = checkout {
            after.path.clone_from(&checkout.path);
            after.github.clone_from(&checkout.github);
            refuse_a_path_in_use(&mut transaction, id, &edit.name, checkout).await?;
        }
        if let Some(kits) = &edit.kits {
            after.kits.clone_from(kits);
        }
        after.setup_script = edit.setup_script.after(after.setup_script);
        after.github_token_command = edit.github_token_command.after(after.github_token_command);
        registered.push(after.clone());
        let new_script = match &edit.setup_script {
            NewValue::Something(script) => Some(script.as_str()),
            NewValue::Unchanged | NewValue::Nothing => None,
        };
        let new_checkout = checkout.map(|checkout| checkout.path.as_str());
        refuse_a_script_in_a_checkout(new_script, new_checkout, &registered)?;
        let mut changes = Vec::new();
        if after != before {
            let edited = EditedRepository::between(before, &after);
            changes.push(Change::RepositoryEdited(edited.into()));
        }
        if let Some(edit_of_paths) = &edit.watched_path {
            changes.extend(change_paths(
                &mut after.watched_paths,
                &edit.name,
                edit_of_paths,
            )?);
        }
        if changes.is_empty() {
            return Ok(());
        }
        update(&mut transaction, id, &after).await?;
        for change in changes {
            record_change(&mut transaction, at, door, change).await?;
        }
        transaction.commit().await?;
        Ok(())
    }

    pub async fn remove_repository(
        &self,
        name: &RepositoryName,
        at: Timestamp,
        door: Door,
    ) -> Result<(), ChangeError> {
        let mut transaction = self.begin_change().await?;
        let id = known_repository_id(&mut transaction, name).await?;
        let workers = query_scalar!(
            "SELECT name FROM workers WHERE repository_id = ?1 AND name_freed_at_ms IS NULL
             ORDER BY name",
            id
        )
        .fetch_all(&mut *transaction)
        .await?;
        let tasks = unfinished_tasks(&mut transaction, id).await?;
        if !workers.is_empty() || !tasks.is_empty() {
            return Err(ChangeError::RepositoryInUse {
                repository: name.clone(),
                workers,
                tasks: tasks.into_iter().map(|task| task.id).collect(),
            });
        }
        let at_ms = at.as_millisecond();
        query!(
            "UPDATE repositories SET removed_at_ms = ?1 WHERE id = ?2",
            at_ms,
            id
        )
        .execute(&mut *transaction)
        .await?;
        let change = Change::RepositoryRemoved {
            name: name.to_string(),
        };
        record_change(&mut transaction, at, door, change).await?;
        transaction.commit().await?;
        Ok(())
    }

    pub async fn repositories(&self) -> Result<Vec<Repository>, StoreError> {
        repositories(&self.reading).await.map_err(StoreError::Read)
    }
}

pub async fn repository_id(
    connection: &mut SqliteConnection,
    name: &RepositoryName,
) -> Result<Option<i64>, sqlx::Error> {
    let name = name.as_str();
    query_scalar!(
        r#"SELECT id AS "id!" FROM repositories WHERE name = ?1 AND removed_at_ms IS NULL"#,
        name
    )
    .fetch_optional(connection)
    .await
}

async fn known_repository_id(
    connection: &mut SqliteConnection,
    name: &RepositoryName,
) -> Result<i64, ChangeError> {
    let id = repository_id(connection, name).await?;
    Ok(id.ok_or_else(|| Unknown::Repository(name.clone()))?)
}

struct UnfinishedTask {
    id: TaskId,
    is_pull_request: bool,
    is_claimed: bool,
}

async fn unfinished_tasks(
    connection: &mut SqliteConnection,
    repository: i64,
) -> Result<Vec<UnfinishedTask>, sqlx::Error> {
    query!(
        r#"SELECT id AS "id!", kind = 'pull-request' AS "is_pull_request!: bool",
               EXISTS (SELECT 1 FROM claims WHERE task_id = tasks.id AND ended_at_ms IS NULL)
                   AS "is_claimed!: bool"
           FROM tasks
           WHERE repository_id = ?1 AND completed_at_ms IS NULL AND cancelled_at_ms IS NULL
           ORDER BY id"#,
        repository
    )
    .map(|row| UnfinishedTask {
        id: TaskId(row.id),
        is_pull_request: row.is_pull_request,
        is_claimed: row.is_claimed,
    })
    .fetch_all(connection)
    .await
}

async fn refuse_a_path_in_use(
    connection: &mut SqliteConnection,
    id: i64,
    name: &RepositoryName,
    checkout: &Checkout,
) -> Result<(), ChangeError> {
    let unfinished = unfinished_tasks(connection, id).await?;
    let ids_where = |is_in_the_way: fn(&UnfinishedTask) -> bool| -> Vec<TaskId> {
        let in_the_way = unfinished.iter().filter(|task| is_in_the_way(task));
        in_the_way.map(|task| task.id).collect()
    };
    let claimed = ids_where(|task| task.is_claimed);
    if !claimed.is_empty() {
        return Err(ChangeError::RepositoryTasksClaimed {
            repository: name.clone(),
            tasks: claimed,
        });
    }
    let pull_requests = ids_where(|task| task.is_pull_request);
    if checkout.github.is_none() && !pull_requests.is_empty() {
        return Err(ChangeError::RepositoryNeededOnGitHub {
            repository: name.clone(),
            tasks: pull_requests,
        });
    }
    Ok(())
}

async fn update(
    connection: &mut SqliteConnection,
    id: i64,
    repository: &Repository,
) -> Result<(), sqlx::Error> {
    let kits = Json(&repository.kits);
    let github = repository.github.as_ref();
    let github_owner = github.map(|github| &github.owner);
    let github_name = github.map(|github| &github.name);
    let own = Json(&repository.watched_paths.own);
    let switched_off = Json(&repository.watched_paths.switched_off);
    query!(
        "UPDATE repositories
         SET path = ?1, kits = ?2, setup_script = ?3, github_token_command = ?4,
             github_owner = ?5, github_name = ?6, watched_paths = ?7,
             default_watched_paths_off = ?8
         WHERE id = ?9",
        repository.path,
        kits,
        repository.setup_script,
        repository.github_token_command,
        github_owner,
        github_name,
        own,
        switched_off,
        id
    )
    .execute(connection)
    .await?;
    Ok(())
}

pub async fn repository_to_work_in(
    connection: &mut SqliteConnection,
    kind: TaskKind,
    name: Option<&RepositoryName>,
) -> Result<Option<i64>, ChangeError> {
    let Some(name) = name else {
        return Ok(None);
    };
    let text = name.as_str();
    let repository = query!(
        r#"SELECT id AS "id!", github_owner IS NOT NULL AS "is_on_github!: bool"
           FROM repositories WHERE name = ?1 AND removed_at_ms IS NULL"#,
        text
    )
    .fetch_optional(connection)
    .await?
    .ok_or_else(|| Unknown::Repository(name.clone()))?;
    if kind == TaskKind::PullRequest && !repository.is_on_github {
        return Err(ChangeError::RepositoryNotOnGitHub(name.clone()));
    }
    Ok(Some(repository.id))
}

async fn repositories(executor: impl SqliteExecutor<'_>) -> Result<Vec<Repository>, sqlx::Error> {
    query!(
        r#"SELECT name, path, kits AS "kits: Json<Vec<String>>", setup_script,
               github_token_command, github_owner, github_name,
               watched_paths AS "watched_paths: Json<Vec<WatchedPath>>",
               default_watched_paths_off AS "default_watched_paths_off: Json<Vec<String>>"
           FROM repositories WHERE removed_at_ms IS NULL ORDER BY name"#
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
        watched_paths: WatchedPaths {
            own: row.watched_paths.0,
            switched_off: row.default_watched_paths_off.0,
        },
    })
    .fetch_all(executor)
    .await
}

fn change_paths(
    paths: &mut WatchedPaths,
    name: &RepositoryName,
    edit: &WatchedPathEdit,
) -> Result<Option<Change>, ChangeError> {
    let repository = name.to_string();
    let position = |pattern: &str| paths.own.iter().position(|path| path.pattern == pattern);
    Ok(match edit {
        WatchedPathEdit::Add(path) => {
            if position(&path.pattern).is_some() {
                return Err(ChangeError::WatchedPathTaken {
                    repository: name.clone(),
                    pattern: path.pattern.clone(),
                });
            }
            if paths.own.len() >= MOST_WATCHED_PATHS {
                return Err(ChangeError::TooManyWatchedPaths(name.clone()));
            }
            paths.own.push(path.clone());
            Some(Change::WatchedPathAdded {
                repository,
                pattern: path.pattern.clone(),
                label: path.label.clone(),
            })
        }
        WatchedPathEdit::Remove(pattern) => {
            let position = position(pattern).ok_or_else(|| ChangeError::NoWatchedPath {
                repository: name.clone(),
                pattern: pattern.clone(),
            })?;
            let WatchedPath { pattern, label, .. } = paths.own.remove(position);
            Some(Change::WatchedPathRemoved {
                repository,
                pattern,
                label,
            })
        }
        WatchedPathEdit::SwitchOff(default) if paths.is_on(*default) => {
            let pattern = default.pattern.to_owned();
            paths.switched_off.push(pattern.clone());
            Some(Change::DefaultWatchedPathSwitchedOff {
                repository,
                pattern,
            })
        }
        WatchedPathEdit::SwitchOn(default) if !paths.is_on(*default) => {
            paths.switched_off.retain(|off| off != default.pattern);
            Some(Change::DefaultWatchedPathSwitchedOn {
                repository,
                pattern: default.pattern.into(),
            })
        }
        WatchedPathEdit::SwitchOff(_) | WatchedPathEdit::SwitchOn(_) => None,
    })
}

fn refuse_a_script_in_a_checkout(
    new_script: Option<&str>,
    new_checkout: Option<&str>,
    registered: &[Repository],
) -> Result<(), ChangeError> {
    if let Some(script) = new_script {
        let checkouts = registered.iter().map(|each| each.path.as_str());
        check_setup_script(script, checkouts.chain(new_checkout))?;
    }
    let Some(checkout) = new_checkout else {
        return Ok(());
    };
    for each in registered {
        if let Some(script) = &each.setup_script
            && is_inside(&Route::to(script).places, checkout)
        {
            return Err(ChangeError::CheckoutHoldsSetupScript {
                repository: each.name.clone(),
                script: script.clone(),
            });
        }
    }
    Ok(())
}

pub fn check_setup_script<'a>(
    script: &str,
    mut checkouts: impl Iterator<Item = &'a str>,
) -> Result<(), SetupScriptError> {
    let route = Route::to(script);
    if let Some(reason) = route.failure {
        return Err(SetupScriptError::NotFound {
            script: script.into(),
            reason,
        });
    }
    match checkouts.find(|checkout| is_inside(&route.places, checkout)) {
        None => Ok(()),
        Some(checkout) => Err(SetupScriptError::InCheckout {
            script: script.into(),
            checkout: checkout.into(),
        }),
    }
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
