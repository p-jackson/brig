use std::path::Path;

use brig_domain::{GitHubRepository, NewRepository, RepositoryEdit, RepositoryName, WatchedPaths};

use crate::checkout::{self, CheckoutError};
use crate::{ChangeError, Coordinator, Door, StoreError, Unknown};

/// A git repository registered under a short name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Repository {
    /// The name, which no other Repository has.
    pub name: String,
    /// The absolute path of its checkout, with no symbolic links in it.
    pub path: String,
    /// The kits its Workers get, as they were given.
    pub kits: Vec<String>,
    /// The host-side program that runs once for each new Worker, when it has one.
    pub setup_script: Option<String>,
    /// The command that prints its GitHub token, when it has one.
    pub github_token_command: Option<String>,
    /// Where its `origin` was when its path was last given, when that was on `github.com`.
    pub github: Option<GitHubRepository>,
    /// Its Watched Paths.
    pub watched_paths: WatchedPaths,
}

/// Why a Repository did not pass its check.
#[derive(Debug, thiserror::Error)]
pub enum CheckRepositoryError {
    /// No Repository has the name.
    #[error(transparent)]
    Unknown(#[from] Unknown),
    /// No Sandbox may be made from its checkout.
    #[error(transparent)]
    Checkout(#[from] CheckoutError),
    /// The path it was registered with leads to another place by now.
    #[error("the checkout has moved: {registered} now leads to {now}")]
    Moved {
        /// The path of the checkout at registration.
        registered: String,
        /// Where that path leads now.
        now: String,
    },
    /// Its `origin` is not where it was at registration.
    #[error("`origin` is now {}, and at registration it was {}", place(now.as_ref()), place(registered.as_ref()))]
    OriginMoved {
        /// Where it is now, when that is on `github.com`.
        now: Option<GitHubRepository>,
        /// Where it was, when that was on `github.com`.
        registered: Option<GitHubRepository>,
    },
    /// The database failed.
    #[error(transparent)]
    Store(#[from] StoreError),
}

fn place(github: Option<&GitHubRepository>) -> String {
    github.map_or_else(
        || "not on github.com".into(),
        |github| format!("{github} on github.com"),
    )
}

impl Coordinator {
    /// Checks a checkout, registers it as a Repository and records it.
    pub async fn add_repository(
        &self,
        repository: &NewRepository,
        door: Door,
    ) -> Result<(), ChangeError> {
        let checkout = checkout::check(Path::new(&repository.path)).await?;
        self.store
            .add_repository(repository, &checkout, self.clock.now(), door)
            .await
    }

    /// Edits a Repository and records what changed. A path that is given is checked as at
    /// registration. An edit that changes nothing is not recorded.
    pub async fn edit_repository(
        &self,
        edit: &RepositoryEdit,
        door: Door,
    ) -> Result<(), ChangeError> {
        let checkout = match &edit.path {
            None => None,
            Some(path) => Some(checkout::check(Path::new(path)).await?),
        };
        self.store
            .edit_repository(edit, checkout.as_ref(), self.clock.now(), door)
            .await
    }

    /// Removes a Repository that nothing uses and records it. Its name is free again.
    pub async fn remove_repository(
        &self,
        name: &RepositoryName,
        door: Door,
    ) -> Result<(), ChangeError> {
        self.store
            .remove_repository(name, self.clock.now(), door)
            .await
    }

    /// Every Repository that is not removed, by name.
    pub async fn repositories(&self) -> Result<Vec<Repository>, StoreError> {
        self.store.repositories().await
    }

    /// Checks that a Sandbox may be made from a Repository's checkout, as at registration.
    pub async fn check_repository(
        &self,
        name: &RepositoryName,
    ) -> Result<(), CheckRepositoryError> {
        let repositories = self.store.repositories().await?;
        let registered = repositories
            .into_iter()
            .find(|repository| repository.name == name.as_str())
            .ok_or_else(|| Unknown::Repository(name.clone()))?;
        let checkout = checkout::check(Path::new(&registered.path)).await?;
        if checkout.path != registered.path {
            return Err(CheckRepositoryError::Moved {
                registered: registered.path,
                now: checkout.path,
            });
        }
        let (now, registered) = (checkout.github, registered.github);
        if now == registered {
            Ok(())
        } else {
            Err(CheckRepositoryError::OriginMoved { now, registered })
        }
    }
}
