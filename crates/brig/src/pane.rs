use std::time::Duration;

use anyhow::{Error, anyhow};
use brig_coordinator::Paths;
use brig_proto::host::{HoldPaneRequest, WorkStanding};
use tokio::time::{sleep, timeout};
use tonic::{Code, Status};

use crate::client::{CALL_LIMIT, CallError, Client, connect};

const BEFORE_ASKING_AGAIN: Duration = Duration::from_secs(1);

pub struct Pane {
    client: Client,
    worker: String,
}

impl Pane {
    pub async fn open(paths: &Paths, worker: &str) -> Result<(Self, WorkStanding), CallError> {
        let client = connect(paths, None).await?;
        let mut pane = Self {
            client,
            worker: worker.into(),
        };
        let standing = timeout(CALL_LIMIT, pane.hold(None)).await;
        let standing = standing.map_err(|_| CallError::TookTooLong)??;
        Ok((pane, standing))
    }

    pub async fn hold_until_lost(&mut self, mut known: WorkStanding) -> Error {
        loop {
            match self.hold(Some(known)).await {
                Ok(standing) => known = standing,
                Err(status) if is_final(&status) => return self.lost(status),
                Err(_) => sleep(BEFORE_ASKING_AGAIN).await,
            }
            if known == WorkStanding::Removed {
                return self.removed();
            }
        }
    }

    pub async fn check_not_lost(&mut self) -> Result<(), Error> {
        match timeout(CALL_LIMIT, self.hold(None)).await {
            Ok(Ok(WorkStanding::Removed)) => Err(self.removed()),
            Ok(Err(status)) if is_final(&status) => Err(self.lost(status)),
            _ => Ok(()),
        }
    }

    pub fn removed(&self) -> Error {
        anyhow!("the Worker {} is removed", self.worker)
    }

    async fn hold(&mut self, known: Option<WorkStanding>) -> Result<WorkStanding, Status> {
        let request = HoldPaneRequest {
            name: self.worker.clone(),
            known: known.map(Into::into),
        };
        let answer = self.client.hold_pane(request).await?;
        Ok(answer.into_inner().standing())
    }

    fn lost(&self, status: Status) -> Error {
        if status.code() == Code::NotFound {
            return self.removed();
        }
        let worker = &self.worker;
        Error::from(CallError::from(status)).context(format!(
            "this pane lost the Worker {worker} while the Coordinator was away"
        ))
    }
}

fn is_final(status: &Status) -> bool {
    let may_pass = matches!(
        status.code(),
        Code::Unavailable | Code::Unknown | Code::Cancelled | Code::Internal
    );
    !may_pass && std::error::Error::source(status).is_none()
}
