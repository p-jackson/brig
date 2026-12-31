use std::time::Duration;

use anyhow::{Error, anyhow};
use brig_coordinator::Paths;
use brig_proto::host::{HoldPaneRequest, PaneTaken, WorkStanding};
use tokio::time::{sleep, timeout};
use tonic::{Code, Status};

use crate::client::{CALL_LIMIT, CallError, Client, connect};
use crate::output::warn;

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

    pub async fn hold_again(&mut self) -> Result<WorkStanding, Error> {
        let mut has_said_so = false;
        loop {
            let answer = timeout(CALL_LIMIT, self.hold(None)).await;
            let status = match answer.map_err(|_| CallError::TookTooLong)? {
                Ok(standing) => return Ok(standing),
                Err(status) => status,
            };
            if let Some(lost) = self.lost(&status) {
                return Err(lost);
            }
            match CallError::from(status) {
                CallError::NotReachable(_) if has_said_so => {}
                CallError::NotReachable(_) => {
                    warn("no Session is started before the Coordinator is back");
                    has_said_so = true;
                }
                error => return Err(error.into()),
            }
            sleep(BEFORE_ASKING_AGAIN).await;
        }
    }

    pub async fn hold_until_lost(&mut self, mut known: WorkStanding) -> Error {
        while known != WorkStanding::Removed {
            match self.hold(Some(known)).await {
                Ok(standing) => known = standing,
                Err(status) => match self.lost(&status) {
                    Some(lost) => return lost,
                    None => sleep(BEFORE_ASKING_AGAIN).await,
                },
            }
        }
        self.removed()
    }

    pub async fn check_not_lost(&mut self) -> Result<(), Error> {
        match timeout(CALL_LIMIT, self.hold(None)).await {
            Ok(Ok(WorkStanding::Removed)) => Err(self.removed()),
            Ok(Err(status)) => self.lost(&status).map_or(Ok(()), Err),
            Ok(Ok(_)) | Err(_) => Ok(()),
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

    fn lost(&self, status: &Status) -> Option<Error> {
        if status.code() == Code::NotFound {
            return Some(self.removed());
        }
        PaneTaken::from_status(status)?;
        let worker = &self.worker;
        let error = Error::from(CallError::from(status.clone()));
        Some(error.context(format!(
            "this pane lost the Worker {worker} while the Coordinator was away"
        )))
    }
}

#[cfg(test)]
mod tests {
    use std::collections::VecDeque;
    use std::fs;
    use std::sync::Mutex;

    use brig_proto::host::HoldPaneResponse;
    use brig_proto::host::host_service_server::{HostService, HostServiceServer};
    use brig_proto::worker::RefusalReason;
    use tokio::net::UnixListener;
    use tokio_stream::wrappers::UnixListenerStream;
    use tonic::transport::Server;
    use tonic::{Request, Response};

    use super::*;

    struct Refuses(Mutex<VecDeque<Status>>);

    #[tonic::async_trait]
    impl HostService for Refuses {
        async fn hold_pane(
            &self,
            _: Request<HoldPaneRequest>,
        ) -> Result<Response<HoldPaneResponse>, Status> {
            Err(self.0.lock().unwrap().pop_front().unwrap())
        }
    }

    #[tokio::test]
    async fn only_a_taken_pane_or_a_removed_worker_is_lost() {
        let taken = PaneTaken {
            worker: "ada".into(),
        };
        let refusals = [
            RefusalReason::Version.status(),
            Status::unimplemented("an older Coordinator"),
            taken.status_saying("it is taken"),
            RefusalReason::Version.status(),
            Status::not_found("there is no such Worker"),
            RefusalReason::Version.status(),
        ];
        let home = tempfile::tempdir().unwrap();
        let paths = Paths::under(home.path());
        fs::create_dir(paths.data_directory()).unwrap();
        let listener = UnixListener::bind(paths.socket()).unwrap();
        let coordinator = Refuses(Mutex::new(refusals.into()));
        tokio::spawn(Server::builder().serve_with_incoming(
            HostServiceServer::new(coordinator),
            UnixListenerStream::new(listener),
        ));
        let mut pane = Pane {
            client: connect(&paths, None).await.unwrap(),
            worker: "ada".into(),
        };
        let lost = pane.hold_until_lost(WorkStanding::HoldingTask).await;
        assert!(lost.to_string().starts_with("this pane lost"), "{lost:#}");
        pane.check_not_lost().await.unwrap();
        let lost = pane.check_not_lost().await.unwrap_err();
        assert_eq!(lost.to_string(), "the Worker ada is removed");
        let refused = pane.hold_again().await.unwrap_err();
        let refused = refused.downcast_ref();
        assert!(matches!(refused, Some(CallError::Refused(_))));
    }
}
