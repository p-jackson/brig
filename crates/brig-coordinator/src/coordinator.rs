use std::collections::BTreeSet;
use std::error::Error;
use std::time::Duration;

use jiff::Timestamp;
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};

use crate::store::Store;
use crate::worker_port::WorkerPort;
use crate::{COMMIT, Clock, Status, StoreError, VERSION, WorkerPorts};

const BETWEEN_SIGNS_OF_LIFE: Duration = Duration::from_secs(60);

/// The one layer that every door to the Coordinator calls.
pub struct Coordinator {
    pub(crate) store: Store,
    pub(crate) clock: Clock,
    pub(crate) worker_ports: WorkerPorts,
    pub(crate) taken_ports: BTreeSet<u16>,
    opened: UnboundedSender<WorkerPort>,
    started_at: Timestamp,
}

impl Coordinator {
    pub(crate) async fn start(
        store: Store,
        clock: Clock,
        worker_ports: WorkerPorts,
    ) -> Result<(Self, UnboundedReceiver<WorkerPort>), StoreError> {
        let (opened, to_serve) = unbounded_channel();
        let mut coordinator = Self {
            started_at: clock.now(),
            store,
            clock,
            worker_ports,
            taken_ports: BTreeSet::new(),
            opened,
        };
        for worker in coordinator.store.workers().await? {
            let (name, port) = (worker.name.clone(), worker.port);
            match WorkerPort::open(worker).await {
                Ok(port) => coordinator.open(port),
                Err(error) => {
                    tracing::warn!(worker = name, port, %error, "could not open a Worker's port");
                    coordinator.taken_ports.insert(port);
                }
            }
        }
        Ok((coordinator, to_serve))
    }

    pub(crate) fn open(&self, port: WorkerPort) {
        let _ = self.opened.send(port);
    }

    pub(crate) fn status(&self) -> Status {
        let uptime = self.clock.now().duration_since(self.started_at);
        Status {
            version: VERSION,
            commit: COMMIT,
            protocol_version: brig_proto::PROTOCOL_VERSION,
            uptime: uptime.try_into().unwrap_or_default(),
        }
    }

    pub(crate) async fn record_start(&self) -> Result<i64, StoreError> {
        self.store.record_start(self.started_at).await
    }

    pub(crate) async fn record_signs_of_life(&self, run: i64) -> ! {
        let mut last_alive_at = self.started_at;
        loop {
            self.clock
                .sleep_since(last_alive_at, BETWEEN_SIGNS_OF_LIFE)
                .await;
            last_alive_at = self.clock.now();
            if let Err(error) = self.store.record_alive(run, last_alive_at).await {
                let error: &dyn Error = &error;
                tracing::warn!(error, "could not record that the Coordinator is alive");
            }
        }
    }
}
