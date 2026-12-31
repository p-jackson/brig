use std::time::{Duration, SystemTime};

use anyhow::{Context, Error, Result};
use brig_proto::worker::CheckInRequest;

use crate::client::{Coordinator, UsageError};
use crate::notes::{Notes, NotesFile};
use crate::sandbox::home_directory;
use crate::tasks::lost_in_words;

const CALL_LIMIT: Duration = Duration::from_secs(2);
const PAUSE: Duration = Duration::from_mins(5);
const PAUSE_AFTER_A_FAILURE: Duration = Duration::from_secs(30);

#[derive(Debug, thiserror::Error)]
#[error(
    "{0}\nThis Worker no longer holds the Task. Stop work on it now. \
     Do not commit, push or open anything more. Tell the Operator so in one line."
)]
pub struct StopWork(String);

pub async fn run() -> Result<()> {
    let home = home_directory().context("there is no home directory to keep notes in")?;
    fire(
        &NotesFile::in_home(home),
        SystemTime::now(),
        Coordinator::from_environment,
    )
    .await
}

async fn fire(
    file: &NotesFile,
    now: SystemTime,
    coordinator: impl FnOnce() -> Result<Coordinator, UsageError>,
) -> Result<()> {
    if !is_call_due(file.read()?, now)? {
        return Ok(());
    }
    let Some(_alone) = file.lock_unless_locked()? else {
        return Ok(());
    };
    let mut notes = file.read()?;
    if !is_call_due(notes.clone(), now)? {
        return Ok(());
    }
    let coordinator = coordinator().map_err(|error| Error::msg(error.to_string()))?;
    let failed_before = notes.last_failed_try.replace(now);
    file.write(&notes)?;
    let answer = coordinator
        .call_once_within(CALL_LIMIT, async |client| {
            client.check_in(CheckInRequest {}).await
        })
        .await;
    let Ok(answer) = answer else {
        return Ok(());
    };
    notes.last_check_in = Some(now);
    notes.last_failed_try = failed_before;
    notes.no_longer_held = answer.last_held.as_ref().map(lost_in_words);
    let written = file.write(&notes);
    still_held(notes)?;
    written
}

fn is_call_due(notes: Notes, now: SystemTime) -> Result<bool, StopWork> {
    let is_within = |pause, at: Option<SystemTime>| {
        at.is_some_and(|at| now.duration_since(at).is_ok_and(|age| age < pause))
    };
    let is_due = !is_within(PAUSE, notes.last_check_in)
        && !is_within(PAUSE_AFTER_A_FAILURE, notes.last_failed_try);
    still_held(notes)?;
    Ok(is_due)
}

fn still_held(notes: Notes) -> Result<(), StopWork> {
    notes
        .no_longer_held
        .map_or(Ok(()), |lost| Err(StopWork(lost)))
}

#[cfg(test)]
mod tests {
    use std::collections::VecDeque;
    use std::fs;
    use std::future::pending;
    use std::path::PathBuf;
    use std::sync::{Arc, Mutex};

    use brig_proto::worker::worker_service_server::{WorkerService, WorkerServiceServer};
    use brig_proto::worker::{CheckInResponse, ClaimEnd, LostTask, RefusalReason, TaskTitle};
    use tempfile::TempDir;
    use tokio::net::TcpListener;
    use tokio::time::Instant;
    use tonic::transport::Server;
    use tonic::transport::server::TcpIncoming;
    use tonic::{Request, Response, Status};

    use super::*;

    enum Answer {
        Holds,
        HoldsNothing,
        Lost(ClaimEnd),
        Refuse,
        Nothing,
    }

    #[derive(Clone)]
    struct StandIn {
        answers: Arc<Mutex<VecDeque<Answer>>>,
    }

    #[tonic::async_trait]
    impl WorkerService for StandIn {
        async fn check_in(
            &self,
            _: Request<CheckInRequest>,
        ) -> Result<Response<CheckInResponse>, Status> {
            let answer = self.answers.lock().unwrap().pop_front();
            let (id, title) = (7, "Look into caching".into());
            let mut response = CheckInResponse::default();
            match answer.unwrap() {
                Answer::Holds => response.held = Some(TaskTitle { id, title }),
                Answer::HoldsNothing => {}
                Answer::Lost(end) => {
                    let end = end.into();
                    response.last_held = Some(LostTask { id, title, end });
                }
                Answer::Refuse => return Err(RefusalReason::Stopping.status()),
                Answer::Nothing => pending().await,
            }
            Ok(Response::new(response))
        }
    }

    struct Hook {
        _directory: TempDir,
        home: PathBuf,
        url: String,
        stand_in: StandIn,
    }

    impl Hook {
        async fn answered_with(answers: impl IntoIterator<Item = Answer>) -> Self {
            let answers = Arc::new(Mutex::new(answers.into_iter().collect()));
            let stand_in = StandIn { answers };
            let service = WorkerServiceServer::new(stand_in.clone());
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let url = format!("http://{}", listener.local_addr().unwrap());
            let incoming = TcpIncoming::from(listener);
            tokio::spawn(Server::builder().serve_with_incoming(service, incoming));
            let directory = tempfile::tempdir().unwrap();
            Self {
                home: directory.path().to_owned(),
                _directory: directory,
                url,
                stand_in,
            }
        }

        fn file(&self) -> NotesFile {
            NotesFile::in_home(self.home.clone())
        }

        async fn fires_at(&self, seconds: u64) -> Option<String> {
            let coordinator = || Coordinator::at(self.url.clone(), "token");
            let fired = fire(&self.file(), at(seconds), coordinator).await;
            fired
                .err()
                .map(|error| error.downcast::<StopWork>().unwrap().to_string())
        }

        fn answers_left(&self) -> usize {
            self.stand_in.answers.lock().unwrap().len()
        }
    }

    fn at(seconds: u64) -> SystemTime {
        SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000 + seconds)
    }

    #[tokio::test]
    async fn it_calls_once_every_five_minutes() {
        let hook = Hook::answered_with([Answer::Holds, Answer::HoldsNothing]).await;
        for (seconds, answers_left) in [(0, 1), (1, 1), (299, 1), (300, 0), (599, 0)] {
            assert_eq!(hook.fires_at(seconds).await, None);
            assert_eq!(hook.answers_left(), answers_left, "{seconds}");
        }
    }

    #[tokio::test]
    async fn a_failed_try_is_silent_and_is_followed_by_none_for_thirty_seconds() {
        let hook = Hook::answered_with([Answer::Refuse, Answer::Refuse, Answer::Holds]).await;
        for (seconds, answers_left) in [(0, 2), (29, 2), (30, 1), (59, 1), (60, 0), (359, 0)] {
            assert_eq!(hook.fires_at(seconds).await, None);
            assert_eq!(hook.answers_left(), answers_left, "{seconds}");
        }
    }

    #[tokio::test(start_paused = true)]
    async fn a_coordinator_that_does_not_answer_is_given_up_after_two_seconds() {
        let hook = Hook::answered_with([Answer::Nothing, Answer::Holds]).await;
        let started = Instant::now();
        assert_eq!(hook.fires_at(0).await, None);
        assert_eq!(started.elapsed().as_secs(), 2);
        assert_eq!(hook.fires_at(29).await, None);
        assert_eq!(hook.answers_left(), 1);
    }

    #[tokio::test]
    async fn a_lost_task_is_told_at_every_firing_without_a_call() {
        for (end, how) in [
            (ClaimEnd::Cancelled, "cancelled"),
            (ClaimEnd::Released, "released"),
            (ClaimEnd::Rejected, "rejected"),
        ] {
            let hook = Hook::answered_with([Answer::Lost(end), Answer::Holds]).await;
            let message = format!(
                "Task 7 was {how}: Look into caching\nThis Worker no longer holds the Task. \
                 Stop work on it now. Do not commit, push or open anything more. \
                 Tell the Operator so in one line."
            );
            for seconds in [0, 1, 300, 100_000] {
                assert_eq!(hook.fires_at(seconds).await.as_ref(), Some(&message));
            }
            assert_eq!(hook.answers_left(), 1);
        }
    }

    #[tokio::test]
    async fn three_facts_are_kept_and_nothing_else() {
        let hook = Hook::answered_with([Answer::Refuse, Answer::Lost(ClaimEnd::Cancelled)]).await;
        hook.fires_at(0).await;
        hook.fires_at(30).await;
        let expected = Notes {
            last_check_in: Some(at(30)),
            last_failed_try: Some(at(0)),
            no_longer_held: Some("Task 7 was cancelled: Look into caching".into()),
        };
        assert_eq!(hook.file().read().unwrap(), expected);
        let mut names: Vec<_> = fs::read_dir(&hook.home)
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect();
        names.sort();
        assert_eq!(names, [".brig-worker.json", ".brig-worker.lock"]);
    }

    #[tokio::test]
    async fn while_another_firing_calls_it_makes_no_call() {
        let hook = Hook::answered_with([Answer::Holds]).await;
        let file = hook.file();
        let other = file.lock_unless_locked().unwrap().unwrap();
        assert_eq!(hook.fires_at(0).await, None);
        assert_eq!(hook.answers_left(), 1);
        drop(other);
        assert_eq!(hook.fires_at(0).await, None);
        assert_eq!(hook.answers_left(), 0);
    }

    #[tokio::test]
    async fn without_a_place_to_keep_the_time_of_the_try_it_makes_no_call() {
        let hook = Hook::answered_with([Answer::Holds]).await;
        fs::create_dir(hook.home.join(".brig-worker.new")).unwrap();
        let coordinator = || Coordinator::at(hook.url.clone(), "token");
        let error = fire(&hook.file(), at(0), coordinator).await.unwrap_err();
        assert!(!error.is::<StopWork>());
        assert_eq!(hook.answers_left(), 1);
    }

    #[tokio::test]
    async fn notes_that_make_no_sense_do_not_keep_it_from_calling() {
        let hook = Hook::answered_with([Answer::Holds, Answer::Holds]).await;
        fs::write(hook.home.join(".brig-worker.json"), "{").unwrap();
        assert_eq!(hook.fires_at(600).await, None);
        assert_eq!(hook.answers_left(), 1);
        let after_the_clock_went_back = 0;
        assert_eq!(hook.fires_at(after_the_clock_went_back).await, None);
        assert_eq!(hook.answers_left(), 0);
    }
}
