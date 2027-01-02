use std::time::Duration;

use anyhow::{Error, Result, anyhow, bail};
use brig_coordinator::Paths;
use brig_proto::host::{HoldPaneRequest, HoldPaneResponse, PaneTaken, WorkStanding};
use brig_proto::worker::{Refusal, RefusalReason};
use tokio::time::{sleep, timeout};
use tonic::{Code, Status};

use crate::client::{CALL_LIMIT, CallError, Client, connect};
use crate::output::warn;

const BEFORE_ASKING_AGAIN: Duration = Duration::from_secs(1);
const BEFORE_CHECKING_AGAIN: Duration = Duration::from_millis(50);
const TIME_TO_CHECK: Duration = Duration::from_secs(1);

#[derive(Clone)]
pub struct Pane {
    client: Client,
    worker: String,
    is_looping: bool,
}

impl Pane {
    pub async fn open(
        paths: &Paths,
        worker: &str,
        is_looping: bool,
    ) -> Result<(Self, HoldPaneResponse)> {
        let client = connect(paths, None).await?;
        let mut pane = Self {
            client,
            worker: worker.into(),
            is_looping,
        };
        let answer = timeout(CALL_LIMIT, pane.hold(None)).await;
        let answer = answer.map_err(|_| CallError::TookTooLong)?;
        let answer = pane.understood(answer.map_err(CallError::from)?)?;
        Ok((pane, answer))
    }

    pub fn client(&self) -> Client {
        self.client.clone()
    }

    pub async fn hold_again(&mut self) -> Result<HoldPaneResponse> {
        self.hold_until_answered(None).await
    }

    pub async fn hold_until_another(
        &mut self,
        known: HoldPaneResponse,
    ) -> Result<HoldPaneResponse> {
        self.hold_until_answered(Some(known)).await
    }

    async fn hold_until_answered(
        &mut self,
        known: Option<HoldPaneResponse>,
    ) -> Result<HoldPaneResponse> {
        let mut has_said_so = false;
        loop {
            let answer = match known {
                Some(_) => Ok(self.hold(known).await),
                None => timeout(CALL_LIMIT, self.hold(None)).await,
            };
            let (error, has_failed) = match answer {
                Ok(Ok(answer)) => return self.understood(answer),
                Ok(Err(status)) => {
                    if let Some(lost) = self.lost(&status) {
                        return Err(lost);
                    }
                    let has_failed = has_failed(&status);
                    (CallError::from(status), has_failed)
                }
                Err(_) => (CallError::TookTooLong, false),
            };
            let is_away = matches!(error, CallError::NotReachable(_) | CallError::TookTooLong);
            if !is_away && !has_failed {
                return Err(error.into());
            }
            if !has_said_so {
                let until = "no Session is started before the Coordinator";
                if is_away {
                    warn(&format!("{until} is back"));
                } else {
                    warn(&format!("{until} works again: {error}"));
                }
                has_said_so = true;
            }
            sleep(BEFORE_ASKING_AGAIN).await;
        }
    }

    pub async fn hold_until_over(&mut self, known: &mut HoldPaneResponse) -> Result<()> {
        loop {
            match self.hold(Some(*known)).await {
                Ok(answer) if answer.standing() == WorkStanding::Removed => {
                    return Err(self.removed());
                }
                Ok(answer) => {
                    let is_over = is_over(*known, answer);
                    *known = answer;
                    if is_over && self.is_looping {
                        return Ok(());
                    }
                }
                Err(status) => match self.lost(&status) {
                    Some(lost) => return Err(lost),
                    None => sleep(BEFORE_ASKING_AGAIN).await,
                },
            }
        }
    }

    pub async fn check_not_lost(&mut self) -> Result<()> {
        match timeout(CALL_LIMIT, self.hold(None)).await {
            Ok(Ok(answer)) => self.understood(answer).map(|_| ()),
            Ok(Err(status)) => self.lost(&status).map_or(Ok(()), Err),
            Err(_) => Ok(()),
        }
    }

    pub async fn is_lost(&mut self) -> bool {
        let check = async {
            loop {
                match self.hold(None).await {
                    Ok(answer) => return answer.standing() == WorkStanding::Removed,
                    Err(status) if self.lost(&status).is_some() => return true,
                    Err(_) => sleep(BEFORE_CHECKING_AGAIN).await,
                }
            }
        };
        timeout(TIME_TO_CHECK, check).await.unwrap_or(false)
    }

    fn removed(&self) -> Error {
        anyhow!("the Worker {} is removed", self.worker)
    }

    fn understood(&self, answer: HoldPaneResponse) -> Result<HoldPaneResponse> {
        match answer.standing() {
            WorkStanding::Removed => Err(self.removed()),
            WorkStanding::Unspecified => bail!(
                "the running Coordinator gave an answer this command does not know: restart the \
                 Coordinator"
            ),
            WorkStanding::NothingToDo | WorkStanding::TaskClaimable | WorkStanding::HoldingTask => {
                Ok(answer)
            }
        }
    }

    async fn hold(&mut self, known: Option<HoldPaneResponse>) -> Result<HoldPaneResponse, Status> {
        let request = HoldPaneRequest {
            name: self.worker.clone(),
            known: known.map(|known| known.standing),
            known_task_id: known.and_then(|known| known.task_id),
            is_looping: self.is_looping,
        };
        Ok(self.client.hold_pane(request).await?.into_inner())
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

fn has_failed(status: &Status) -> bool {
    Refusal::from_status(status)
        .is_some_and(|refusal| refusal.reason() == RefusalReason::CoordinatorFailed)
}

pub fn is_over(known: HoldPaneResponse, now: HoldPaneResponse) -> bool {
    let was_holding = known.standing() == WorkStanding::HoldingTask;
    match now.standing() {
        WorkStanding::NothingToDo => true,
        WorkStanding::TaskClaimable => was_holding,
        WorkStanding::HoldingTask => was_holding && known.task_id != now.task_id,
        WorkStanding::Removed | WorkStanding::Unspecified => false,
    }
}

#[cfg(test)]
mod tests {
    use std::collections::VecDeque;
    use std::fs;
    use std::sync::Mutex;

    use brig_proto::host::host_service_server::{HostService, HostServiceServer};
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

    fn answer(standing: WorkStanding, task_id: Option<i64>) -> HoldPaneResponse {
        HoldPaneResponse {
            standing: standing.into(),
            task_id,
        }
    }

    #[test]
    fn a_session_is_over_when_its_task_is_or_when_there_is_none_for_it() {
        let nothing = answer(WorkStanding::NothingToDo, None);
        let claimable = answer(WorkStanding::TaskClaimable, None);
        let [first, second] = [1, 2].map(|task| answer(WorkStanding::HoldingTask, Some(task)));
        for (known, now, expected) in [
            (claimable, nothing, true),
            (claimable, claimable, false),
            (claimable, first, false),
            (first, nothing, true),
            (first, claimable, true),
            (first, first, false),
            (first, second, true),
        ] {
            assert_eq!(is_over(known, now), expected, "{known:?} {now:?}");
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
            RefusalReason::CoordinatorFailed.status(),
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
            is_looping: false,
        };
        let mut known = answer(WorkStanding::HoldingTask, Some(1));
        let lost = pane.hold_until_over(&mut known).await.unwrap_err();
        assert!(lost.to_string().starts_with("this pane lost"), "{lost:#}");
        pane.check_not_lost().await.unwrap();
        let lost = pane.check_not_lost().await.unwrap_err();
        assert_eq!(lost.to_string(), "the Worker ada is removed");
        let refused = pane.hold_again().await.unwrap_err();
        let refused = refused.downcast_ref();
        assert!(matches!(refused, Some(CallError::Refused(_))));
    }
}
