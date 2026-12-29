//! The Coordinator: its store, its services, its listeners and its configuration.

mod changes;
mod clock;
mod config;
mod coordinator;
mod gate;
mod host_service;
mod paths;
mod project;
mod run;
mod server;
mod socket;
mod status;
mod store;
mod worker_port;
mod worker_service;
mod workers;

pub use changes::{Change, ChangeError, Door, HostSideChange};
pub use clock::Clock;
pub use config::{Config, ConfigError, WorkerPorts};
pub use coordinator::Coordinator;
pub use paths::{Paths, PathsError};
pub use project::Project;
pub use run::{RunError, run, with_coordinator};
pub use socket::SocketError;
pub use status::{COMMIT, Status, VERSION, VERSION_AND_COMMIT};
pub use store::StoreError;
pub use workers::{
    ConfirmWorkerError, NewWorker, RegisterWorkerError, Registration, Worker, WorkerStanding,
};
