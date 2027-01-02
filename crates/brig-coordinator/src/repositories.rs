use std::path::Path;
use std::sync::Arc;

use brig_domain::{GitHubRepository, NewRepository, RepositoryEdit, RepositoryName, WatchedPaths};

use crate::checkout::{self, CheckoutError};
use crate::store::check_setup_script;
use crate::{ChangeError, Coordinator, Door, SetupScriptError, StoreError, Unknown, Update};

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
    /// Its setup script may not be used.
    #[error(transparent)]
    SetupScript(#[from] SetupScriptError),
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
    /// Checks a checkout, registers it as a Repository and records it. Once the checkout is checked
    /// this runs to its end, also when the caller stops waiting for it.
    pub async fn add_repository(
        self: &Arc<Self>,
        repository: &NewRepository,
        door: Door,
    ) -> Result<(), ChangeError> {
        let checkout = checkout::check(Path::new(&repository.path)).await?;
        let repository = repository.clone();
        self.to_its_end(move |coordinator| async move {
            let (store, at) = (&coordinator.store, coordinator.clock.now());
            let added = store.add_repository(&repository, &checkout, at, door);
            added.await?;
            coordinator.tell(Update::Repositories);
            Ok(())
        })
        .await
    }

    /// Edits a Repository and records what changed. A path that is given is checked as at
    /// registration. An edit that changes nothing is not recorded. Once the path is checked this runs
    /// to its end, also when the caller stops waiting for it.
    pub async fn edit_repository(
        self: &Arc<Self>,
        edit: &RepositoryEdit,
        door: Door,
    ) -> Result<(), ChangeError> {
        let checkout = match &edit.path {
            None => None,
            Some(path) => Some(checkout::check(Path::new(path)).await?),
        };
        let edit = edit.clone();
        self.to_its_end(move |coordinator| async move {
            let (store, at) = (&coordinator.store, coordinator.clock.now());
            let edited = store.edit_repository(&edit, checkout.as_ref(), at, door);
            edited.await?;
            coordinator.tell(Update::Repositories);
            Ok(())
        })
        .await
    }

    /// Removes a Repository that nothing uses and records it. Its name is free again. Once begun this
    /// runs to its end, also when the caller stops waiting for it.
    pub async fn remove_repository(
        self: &Arc<Self>,
        name: &RepositoryName,
        door: Door,
    ) -> Result<(), ChangeError> {
        let name = name.clone();
        self.to_its_end(move |coordinator| async move {
            let at = coordinator.clock.now();
            coordinator.store.remove_repository(&name, at, door).await?;
            coordinator.tell(Update::Repositories);
            Ok(())
        })
        .await
    }

    /// Every Repository that is not removed, by name.
    pub async fn repositories(&self) -> Result<Vec<Repository>, StoreError> {
        self.store.repositories().await
    }

    /// Checks that a Sandbox may be made from a Repository's checkout and its setup script run for
    /// it, as at registration.
    pub async fn check_repository(
        &self,
        name: &RepositoryName,
    ) -> Result<(), CheckRepositoryError> {
        let repositories = self.store.repositories().await?;
        let registered = repositories
            .iter()
            .find(|repository| repository.name == name.as_str())
            .ok_or_else(|| Unknown::Repository(name.clone()))?;
        let checkout = checkout::check(Path::new(&registered.path)).await?;
        if checkout.path != registered.path {
            return Err(CheckRepositoryError::Moved {
                registered: registered.path.clone(),
                now: checkout.path,
            });
        }
        if checkout.github != registered.github {
            return Err(CheckRepositoryError::OriginMoved {
                now: checkout.github,
                registered: registered.github.clone(),
            });
        }
        if let Some(script) = &registered.setup_script {
            let checkouts = repositories.iter().map(|repository| &*repository.path);
            check_setup_script(script, checkouts)?;
        }
        Ok(())
    }
}
