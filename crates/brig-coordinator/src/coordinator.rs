use std::time::Duration;

use jiff::Timestamp;

use crate::store::{Store, StoreError};
use crate::{COMMIT, Clock, Status, VERSION};

const BETWEEN_SIGNS_OF_LIFE: Duration = Duration::from_secs(60);

pub struct Coordinator {
    store: Store,
    clock: Clock,
    run: i64,
    started_at: Timestamp,
}

impl Coordinator {
    pub async fn start(store: Store, clock: Clock) -> Result<Self, StoreError> {
        let started_at = clock.now();
        let run = store.record_start(started_at).await?;
        Ok(Self {
            store,
            clock,
            run,
            started_at,
        })
    }

    pub fn clock(&self) -> &Clock {
        &self.clock
    }

    pub fn status(&self) -> Status {
        let uptime = self.clock.now().duration_since(self.started_at);
        Status {
            version: VERSION,
            commit: COMMIT,
            protocol_version: brig_proto::PROTOCOL_VERSION,
            uptime: uptime.try_into().unwrap_or_default(),
        }
    }

    pub async fn record_signs_of_life(&self) -> ! {
        let mut last_alive_at = self.started_at;
        loop {
            self.clock
                .sleep_since(last_alive_at, BETWEEN_SIGNS_OF_LIFE)
                .await;
            last_alive_at = self.clock.now();
            if let Err(error) = self.store.record_alive(self.run, last_alive_at).await {
                let error: &dyn std::error::Error = &error;
                tracing::warn!(error, "could not record that the Coordinator is alive");
            }
        }
    }
}
