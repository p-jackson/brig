use std::collections::BTreeMap;
use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use anyhow::Result;
use brig_coordinator::fetch_origin_for;
use brig_proto::host::{WaitForUncheckedBaseRequest, WaitForUncheckedBaseResponse};
use tokio::task::JoinSet;
use tokio::time::sleep;

use crate::client::Client;
use crate::output::warn;

const MOST_FETCHES_FOR_A_TASK: u32 = 3;
const BEFORE_ASKING_AGAIN: Duration = Duration::from_secs(1);

#[derive(Clone, Default)]
pub struct FreshOrigin(Arc<Mutex<Fetches>>);

#[derive(Default)]
struct Fetches {
    of_tasks: BTreeMap<i64, u32>,
    failed: Option<String>,
}

impl FreshOrigin {
    pub fn keep(&self, client: Client, worker: &str) -> JoinSet<()> {
        let (fetches, worker) = (self.clone(), worker.to_owned());
        let mut running = JoinSet::new();
        running.spawn(async move { fetches.fetch_when_needed(client, worker).await });
        running
    }

    pub fn say_what_failed(&self) {
        let failed = self.lock().failed.take();
        if let Some(error) = failed {
            warn(&format!(
                "could not fetch the default branch of `origin`, so the Coordinator may ask you to \
                 review a Change only because it does not know the base: {error}"
            ));
        }
    }

    async fn fetch_when_needed(&self, mut client: Client, name: String) {
        let mut request = WaitForUncheckedBaseRequest {
            name,
            ..Default::default()
        };
        loop {
            let Ok(unchecked) = client.wait_for_unchecked_base(request.clone()).await else {
                sleep(BEFORE_ASKING_AGAIN).await;
                continue;
            };
            let unchecked = unchecked.into_inner();
            if self.may_fetch_for(unchecked.task_id) {
                let error = fetch_for(&unchecked).await.err();
                self.lock().failed = error.map(|error| format!("{error:#}"));
            }
            request.known_task_id = Some(unchecked.task_id);
            request.known_base = Some(unchecked.base);
        }
    }

    fn may_fetch_for(&self, task: i64) -> bool {
        let mut fetches = self.lock();
        let of_task = fetches.of_tasks.entry(task).or_default();
        *of_task += 1;
        *of_task <= MOST_FETCHES_FOR_A_TASK
    }

    fn lock(&self) -> MutexGuard<'_, Fetches> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

async fn fetch_for(unchecked: &WaitForUncheckedBaseResponse) -> Result<()> {
    let base = unchecked.base.parse()?;
    Ok(fetch_origin_for(Path::new(&unchecked.checkout), &base).await?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_task_has_three_fetches_and_another_has_its_own() {
        let fetches = FreshOrigin::default();
        let for_one = [1; 5].map(|task| fetches.may_fetch_for(task));
        assert_eq!(for_one, [true, true, true, false, false]);
        assert!(fetches.may_fetch_for(2));
        assert!(!fetches.clone().may_fetch_for(1));
    }
}
