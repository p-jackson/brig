use std::collections::BTreeSet;
use std::io;
use std::ops::RangeInclusive;

use brig_domain::{RepositoryName, WorkerToken};
use jiff::Timestamp;

use crate::coordinator::Coordinator;
use crate::store::StoredWorker;
use crate::worker_port::{WorkerPort, listen_on_free_port};
use crate::{StoreError, Unknown};

/// What the host side says of a Worker it registers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewWorker {
    /// The Worker's name, which no other Worker has.
    pub name: String,
    /// The name of the Worker's Repository, which is registered, or none.
    pub repository_name: Option<RepositoryName>,
    /// The version of the `brig-worker` its Sandbox is made with.
    pub brig_worker_version: String,
    /// The hash of the kits its Sandbox is made with.
    pub kit_hash: String,
}

/// What a Worker needs to reach the Coordinator. The token is shown here and never again.
#[derive(Debug, Clone)]
pub struct Registration {
    /// The id the Coordinator knows the Worker by.
    pub worker: i64,
    /// The token the Coordinator accepts on the Worker's port only.
    pub token: WorkerToken,
    /// The Worker's own port on `127.0.0.1`.
    pub port: u16,
}

/// A Worker as the Coordinator knows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Worker {
    /// The Worker's name.
    pub name: String,
    /// The name of the Worker's Repository, or none.
    pub repository_name: Option<String>,
    /// The version of `brig-worker` the Worker was registered with.
    pub brig_worker_version: String,
    /// The hash of the kits the Worker was registered with.
    pub kit_hash: String,
    /// Whether the Worker can work, and if not, why.
    pub standing: WorkerStanding,
    /// When the Coordinator last accepted a call from it. None when it never has.
    pub last_check_in_at: Option<Timestamp>,
}

/// Whether a Worker can work, and if not, why.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WorkerStanding {
    /// The Worker is registered and not confirmed.
    Pending,
    /// Something else held the Worker's port when the Coordinator started.
    PortTaken(u16),
    /// The Worker is confirmed and its port is open.
    Live,
}

/// Why a Worker was not registered.
#[derive(Debug, thiserror::Error)]
pub enum RegisterWorkerError {
    /// Another Worker has the name.
    #[error("there is already a Worker named {0}")]
    NameTaken(String),
    /// The Repository it was to be made for is not registered.
    #[error(transparent)]
    Unknown(#[from] Unknown),
    /// Every port in the configured range belongs to a Worker or is in use.
    #[error("no port from {} to {} is free", .0.start(), .0.end())]
    NoFreePort(RangeInclusive<u16>),
    /// A port could not be opened, for another reason than being in use.
    #[error("could not open a port for the Worker")]
    Listen(#[source] io::Error),
    /// The operating system gave no random bits to make a token of.
    #[error("could not make a token for the Worker")]
    Token(#[from] getrandom::Error),
    /// The database failed.
    #[error(transparent)]
    Store(#[from] StoreError),
}

/// Why a Worker was not confirmed.
#[derive(Debug, thiserror::Error)]
pub enum ConfirmWorkerError {
    /// No Worker has the name.
    #[error("there is no Worker named {0}")]
    Unknown(String),
    /// The database failed.
    #[error(transparent)]
    Store(#[from] StoreError),
}

impl Coordinator {
    /// Registers a Worker as pending, with a new token and a port of its own that opens at once.
    pub async fn register_worker(
        &self,
        worker: NewWorker,
    ) -> Result<Registration, RegisterWorkerError> {
        let mut bits = [0; 32];
        getrandom::fill(&mut bits)?;
        let token = WorkerToken::from_random_bits(bits);
        let known = self.store.workers().await?;
        let of_others: BTreeSet<u16> = known.iter().map(|worker| worker.port).collect();
        let (port, listener) = listen_on_free_port(&self.config.worker_ports, &of_others).await?;
        let token_hash = token.hash();
        let id = self
            .store
            .add_pending_worker(&worker, &token_hash, port)
            .await?;
        tracing::info!(worker = worker.name, port, "registered a Worker");
        self.open(WorkerPort {
            worker: id,
            worker_name: worker.name,
            repository_name: worker.repository_name.map(|name| name.to_string()),
            token_hash,
            listener,
        });
        Ok(Registration {
            worker: id,
            token,
            port,
        })
    }

    /// Makes a pending Worker live. Confirming it again changes nothing.
    pub async fn confirm_worker(&self, name: &str) -> Result<(), ConfirmWorkerError> {
        if self.store.confirm_worker(name, self.clock.now()).await? {
            Ok(())
        } else {
            Err(ConfirmWorkerError::Unknown(name.into()))
        }
    }

    /// Every Worker, by name.
    pub async fn workers(&self) -> Result<Vec<Worker>, StoreError> {
        let workers = self.store.workers().await?;
        Ok(workers
            .into_iter()
            .map(|worker| Worker {
                standing: self.standing(&worker),
                name: worker.name,
                repository_name: worker.repository_name,
                brig_worker_version: worker.brig_worker_version,
                kit_hash: worker.kit_hash,
                last_check_in_at: worker.last_check_in_at,
            })
            .collect())
    }

    fn standing(&self, worker: &StoredWorker) -> WorkerStanding {
        if !worker.is_confirmed {
            WorkerStanding::Pending
        } else if self.taken_ports.contains(&worker.port) {
            WorkerStanding::PortTaken(worker.port)
        } else {
            WorkerStanding::Live
        }
    }
}

#[cfg(test)]
mod tests {
    use std::net::{Ipv4Addr, TcpListener};

    use super::*;
    use crate::Clock;
    use crate::server::tests::{Served, new_worker, register_repository};

    async fn standings(coordinator: &Coordinator) -> Vec<(String, WorkerStanding)> {
        let workers = coordinator.workers().await.unwrap();
        workers
            .into_iter()
            .map(|worker| (worker.name, worker.standing))
            .collect()
    }

    #[tokio::test]
    async fn a_worker_is_pending_until_it_is_confirmed() {
        let served = Served::new(Clock::system()).await;
        let coordinator = &served.coordinator;
        let ada = NewWorker {
            repository_name: Some(register_repository(coordinator, "brig").await),
            ..new_worker("ada")
        };
        let first = coordinator.register_worker(ada).await.unwrap();
        let second = coordinator
            .register_worker(new_worker("grace"))
            .await
            .unwrap();
        assert_ne!(first.port, second.port);
        assert_ne!(first.token.as_str(), second.token.as_str());
        for _ in 0..2 {
            coordinator.confirm_worker("ada").await.unwrap();
        }
        let expected = Worker {
            name: "ada".into(),
            repository_name: Some("brig".into()),
            brig_worker_version: "0.1.0".into(),
            kit_hash: "c0ffee".into(),
            standing: WorkerStanding::Live,
            last_check_in_at: None,
        };
        assert_eq!(coordinator.workers().await.unwrap()[0], expected);
        let pending = ("grace".to_owned(), WorkerStanding::Pending);
        assert_eq!(standings(coordinator).await[1], pending);
    }

    #[tokio::test]
    async fn only_the_hash_of_the_token_is_stored() {
        let served = Served::new(Clock::system()).await;
        let coordinator = &served.coordinator;
        let ada = coordinator
            .register_worker(new_worker("ada"))
            .await
            .unwrap();
        let stored = coordinator.store.workers().await.unwrap();
        assert_eq!(stored[0].token_hash.as_bytes(), ada.token.hash().as_bytes());
        assert_eq!(stored[0].port, ada.port);
    }

    #[tokio::test]
    async fn a_name_belongs_to_one_worker() {
        let served = Served::new(Clock::system()).await;
        let coordinator = &served.coordinator;
        coordinator
            .register_worker(new_worker("ada"))
            .await
            .unwrap();
        let refused = coordinator.register_worker(new_worker("ada")).await;
        assert!(matches!(refused, Err(RegisterWorkerError::NameTaken(name)) if name == "ada"));
        assert_eq!(coordinator.workers().await.unwrap().len(), 1);
    }

    #[tokio::test]
    async fn a_worker_is_made_only_for_a_registered_repository() {
        let served = Served::new(Clock::system()).await;
        let coordinator = &served.coordinator;
        let ada = NewWorker {
            repository_name: Some("brig".parse().unwrap()),
            ..new_worker("ada")
        };
        let refused = coordinator.register_worker(ada).await.unwrap_err();
        assert_eq!(refused.to_string(), "there is no Repository named `brig`");
        assert_eq!(coordinator.workers().await.unwrap(), []);
    }

    #[tokio::test]
    async fn a_worker_nobody_registered_cannot_be_confirmed() {
        let served = Served::new(Clock::system()).await;
        let refused = served.coordinator.confirm_worker("ada").await;
        assert!(matches!(refused, Err(ConfirmWorkerError::Unknown(name)) if name == "ada"));
    }

    #[tokio::test]
    async fn a_stored_port_that_is_taken_shows_in_the_standing_of_its_worker_only() {
        let served = Served::new(Clock::system()).await;
        let mut ports = Vec::new();
        for name in ["ada", "grace", "mary"] {
            let registered = served.coordinator.register_worker(new_worker(name)).await;
            ports.push(registered.unwrap().port);
        }
        for name in ["ada", "grace"] {
            served.coordinator.confirm_worker(name).await.unwrap();
        }
        let mut held = Vec::new();
        let served = served
            .restart(async || {
                for port in [ports[0], ports[2]] {
                    held.push(TcpListener::bind((Ipv4Addr::LOCALHOST, port)).unwrap());
                }
            })
            .await;
        let expected = [
            ("ada".to_owned(), WorkerStanding::PortTaken(ports[0])),
            ("grace".to_owned(), WorkerStanding::Live),
            ("mary".to_owned(), WorkerStanding::Pending),
        ];
        assert_eq!(standings(&served.coordinator).await, expected);

        held.clear();
        let served = served.restart(async || {}).await;
        let live = ("ada".to_owned(), WorkerStanding::Live);
        assert_eq!(standings(&served.coordinator).await[0], live);
    }
}
