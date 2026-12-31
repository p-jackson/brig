use std::error::Error;
use std::path::PathBuf;
use std::time::Duration;
use std::{env, io, iter};

use brig_proto::worker::attachment_service_client::AttachmentServiceClient;
use brig_proto::worker::worker_service_client::WorkerServiceClient;
use brig_proto::worker::{CausesOfChange, LostTask, Move, Refusal, WaitRequest, WaitResponse};
use brig_proto::{RefusalKind, send_protocol_version};
use h2::Reason;
use tokio::time::{Instant, sleep, timeout, timeout_at};
use tonic::metadata::{Ascii, MetadataValue};
use tonic::service::Interceptor;
use tonic::service::interceptor::InterceptedService;
use tonic::transport::{Channel, Endpoint};
use tonic::{Code, Request, Response, Status, TimeoutExpired};

use crate::tasks::lost_in_words;

const CALL_LIMIT: Duration = Duration::from_secs(30);
const FETCHING_CALL_LIMIT: Duration = Duration::from_secs(90);
const LAST_FETCH_BEGINS_AFTER: Duration = Duration::from_secs(20);
const RETRY_LIMIT: Duration = Duration::from_secs(90);
const FIRST_PAUSES: [Duration; 4] = [
    Duration::from_secs(1),
    Duration::from_secs(2),
    Duration::from_secs(4),
    Duration::from_secs(8),
];
const LATER_PAUSE: Duration = Duration::from_secs(15);
const URL: &str = "BRIG_COORDINATOR_URL";
const TOKEN: &str = "BRIG_WORKER_TOKEN";

type Connection = InterceptedService<Channel, Headers>;
pub type Client = WorkerServiceClient<Connection>;
pub type UploadClient = AttachmentServiceClient<Connection>;

#[derive(Debug, thiserror::Error)]
pub enum UsageError {
    #[error("{0} is not set")]
    NotSet(&'static str),
    #[error("{URL} is not an address such as http://host.docker.internal:24800")]
    Url,
    #[error("{TOKEN} is not a token")]
    Token,
    #[error("this is not a Sandbox, and the command deletes files that only a Sandbox can lose")]
    NotASandbox,
    #[error("could not read the text of {}", path.display())]
    NotReadable { path: PathBuf, source: io::Error },
    #[error("{} is not the TOML file this command takes", path.display())]
    NotToml {
        path: PathBuf,
        source: Box<toml::de::Error>,
    },
}

#[derive(Debug, thiserror::Error)]
pub enum CallError {
    #[error("could not reach the Coordinator at {url}")]
    NotReachable {
        url: String,
        is_connection_lost: bool,
        source: Box<dyn Error + Send + Sync>,
    },
    #[error("refused: {kind}: {reason}")]
    Refused {
        kind: RefusalKind,
        reason: String,
        accepted_next: Vec<Move>,
        causes: Vec<CausesOfChange>,
        wait: Option<Duration>,
    },
}

#[derive(Debug, thiserror::Error)]
#[error("no longer held\n{}", lost_in_words(.0))]
pub struct NoLongerHeld(LostTask);

pub fn still_held(lost: Option<LostTask>) -> Result<(), NoLongerHeld> {
    lost.map_or(Ok(()), |lost| Err(NoLongerHeld(lost)))
}

impl CallError {
    fn is_over_the_rate(&self) -> bool {
        let rate = RefusalKind::Rate;
        matches!(self, Self::Refused { kind, .. } if *kind == rate)
    }

    fn pause_before_retrying(
        &self,
        pauses: &mut impl Iterator<Item = Duration>,
    ) -> Option<Duration> {
        match self {
            Self::NotReachable {
                is_connection_lost: true,
                ..
            }
            | Self::Refused {
                kind: RefusalKind::TryAgain,
                ..
            } => pauses.next(),
            Self::Refused {
                kind: RefusalKind::Rate,
                wait,
                ..
            } => *wait,
            Self::NotReachable { .. } | Self::Refused { .. } => None,
        }
    }
}

#[derive(Clone)]
pub struct Headers {
    authorization: MetadataValue<Ascii>,
}

impl Interceptor for Headers {
    fn call(&mut self, mut request: Request<()>) -> Result<Request<()>, Status> {
        let metadata = request.metadata_mut();
        metadata.insert("authorization", self.authorization.clone());
        send_protocol_version(request)
    }
}

pub struct Coordinator {
    endpoint: Endpoint,
    headers: Headers,
}

impl Coordinator {
    pub fn from_environment() -> Result<Self, UsageError> {
        Self::at(variable(URL)?, &variable(TOKEN)?)
    }

    pub fn at(url: String, token: &str) -> Result<Self, UsageError> {
        let endpoint = Endpoint::from_shared(url)
            .ok()
            .filter(|endpoint| endpoint.uri().scheme_str() == Some("http"))
            .ok_or(UsageError::Url)?
            .connect_timeout(CALL_LIMIT)
            .timeout(CALL_LIMIT);
        let mut authorization: MetadataValue<Ascii> = format!("Bearer {token}")
            .parse()
            .map_err(|_| UsageError::Token)?;
        authorization.set_sensitive(true);
        Ok(Self {
            endpoint,
            headers: Headers { authorization },
        })
    }

    pub async fn call<T>(
        &self,
        make: impl AsyncFn(&mut Client) -> Result<Response<T>, Status>,
    ) -> Result<T, CallError> {
        self.retry(RETRY_LIMIT, RETRY_LIMIT, async |connection| {
            make(&mut Client::new(connection)).await
        })
        .await
    }

    pub async fn call_once_within<T>(
        &self,
        limit: Duration,
        make: impl AsyncFn(&mut Client) -> Result<Response<T>, Status>,
    ) -> Result<T, CallError> {
        let make = async |connection| make(&mut Client::new(connection)).await;
        match timeout(limit, self.call_once(&make)).await {
            Ok(answer) => answer,
            Err(elapsed) => Err(self.not_reachable(false, elapsed)),
        }
    }

    pub async fn upload<T>(
        &self,
        make: impl AsyncFn(&mut UploadClient) -> Result<Response<T>, Status>,
    ) -> Result<T, CallError> {
        self.retry(RETRY_LIMIT, RETRY_LIMIT, async |connection| {
            make(&mut UploadClient::new(connection)).await
        })
        .await
    }

    pub async fn wait(&self, task_id: i64, hold: Duration) -> Result<WaitResponse, CallError> {
        let until = Instant::now() + hold;
        let limit = hold + CALL_LIMIT;
        self.waiting_at_most(limit)
            .retry(hold, limit, async |connection| {
                let left = until.saturating_duration_since(Instant::now());
                let hold_ms = u32::try_from(left.as_millis()).unwrap_or(u32::MAX).max(1);
                let request = WaitRequest { task_id, hold_ms };
                Client::new(connection).wait(request).await
            })
            .await
    }

    pub async fn call_that_fetches<T>(
        &self,
        make: impl AsyncFn(&mut Client) -> Result<Response<T>, Status>,
    ) -> Result<T, CallError> {
        let (begin, end) = (LAST_FETCH_BEGINS_AFTER, FETCHING_CALL_LIMIT);
        self.waiting_at_most(end)
            .retry(begin, end, async |connection| {
                make(&mut Client::new(connection)).await
            })
            .await
    }

    fn waiting_at_most(&self, limit: Duration) -> Self {
        Self {
            endpoint: self.endpoint.clone().timeout(limit),
            headers: self.headers.clone(),
        }
    }

    async fn retry<T>(
        &self,
        try_again_for: Duration,
        give_up_after: Duration,
        make: impl AsyncFn(Connection) -> Result<Response<T>, Status>,
    ) -> Result<T, CallError> {
        let started = Instant::now();
        let last_try_at = started + try_again_for;
        let give_up_at = started + give_up_after;
        let tries_at_the_end = last_try_at < give_up_at;
        let mut pauses = FIRST_PAUSES.into_iter().chain(iter::repeat(LATER_PAUSE));
        loop {
            let error = match timeout_at(give_up_at, self.call_once(&make)).await {
                Ok(Ok(answer)) => return Ok(answer),
                Ok(Err(error)) => error,
                Err(elapsed) => return Err(self.not_reachable(false, elapsed)),
            };
            let left = last_try_at.saturating_duration_since(Instant::now());
            match error.pause_before_retrying(&mut pauses) {
                Some(pause) if pause < left => sleep(pause).await,
                Some(_) if tries_at_the_end && !left.is_zero() && !error.is_over_the_rate() => {
                    sleep(left).await;
                }
                _ => return Err(error),
            }
        }
    }

    async fn call_once<T>(
        &self,
        make: &impl AsyncFn(Connection) -> Result<Response<T>, Status>,
    ) -> Result<T, CallError> {
        let connected = self.endpoint.connect().await;
        let channel = connected.map_err(|error| self.not_reachable(true, error))?;
        let connection = InterceptedService::new(channel, self.headers.clone());
        match make(connection).await {
            Ok(answer) => Ok(answer.into_inner()),
            Err(status) => Err(self.error(&status)),
        }
    }

    fn error(&self, status: &Status) -> CallError {
        if is_deadline(status) {
            return self.not_reachable(false, "it did not answer in time");
        }
        if status.source().is_some() {
            return self.not_reachable(is_connection_lost(status), status.message());
        }
        if let Some(refusal) = Refusal::from_status(status) {
            return CallError::Refused {
                kind: refusal.reason().kind(),
                reason: refusal.to_string(),
                accepted_next: refusal.accepted_next().collect(),
                wait: refusal.wait(),
                causes: refusal.causes,
            };
        }
        let kind = RefusalKind::without_detail(status.code());
        let message = status.message();
        CallError::Refused {
            kind,
            reason: match kind {
                RefusalKind::Size => format!("{message}: shorten the text and make the call again"),
                _ => message.into(),
            },
            accepted_next: Vec::new(),
            causes: Vec::new(),
            wait: None,
        }
    }

    fn not_reachable(
        &self,
        is_connection_lost: bool,
        source: impl Into<Box<dyn Error + Send + Sync>>,
    ) -> CallError {
        CallError::NotReachable {
            url: self.endpoint.uri().to_string(),
            is_connection_lost,
            source: source.into(),
        }
    }
}

fn is_deadline(status: &Status) -> bool {
    match status.source() {
        None => status.code() == Code::Cancelled,
        Some(_) => sources(status).any(<dyn Error>::is::<TimeoutExpired>),
    }
}

fn is_connection_lost(status: &Status) -> bool {
    match sources(status).find_map(<dyn Error>::downcast_ref::<h2::Error>) {
        Some(error) => {
            error.is_io()
                || error.reason() == Some(Reason::REFUSED_STREAM)
                || (error.is_go_away() && error.reason() == Some(Reason::NO_ERROR))
        }
        None => matches!(
            status.code(),
            Code::Unavailable | Code::Unknown | Code::Cancelled
        ),
    }
}

fn sources(status: &Status) -> impl Iterator<Item = &(dyn Error + 'static)> {
    iter::successors(status.source(), |&error| error.source())
}

fn variable(name: &'static str) -> Result<String, UsageError> {
    env::var(name)
        .ok()
        .filter(|value| !value.is_empty())
        .ok_or(UsageError::NotSet(name))
}

#[cfg(test)]
mod tests {
    use std::collections::VecDeque;
    use std::future::pending;
    use std::sync::{Arc, Mutex};

    use brig_proto::worker::worker_service_server::{WorkerService, WorkerServiceServer};
    use brig_proto::worker::{
        HelloRequest, HelloResponse, RefusalReason, ReportRequest, ReportResponse,
    };
    use tokio::net::TcpListener;
    use tonic::transport::Server;
    use tonic::transport::server::TcpIncoming;

    use super::*;
    use crate::exit_code;
    use crate::moves::hand_in;

    const UNTIL_THE_LAST_TRY: Duration = Duration::from_secs(75);

    const HOLD: Duration = Duration::from_secs(100);

    enum Answer {
        Accept,
        Refuse(Status),
        Nothing,
    }

    #[derive(Clone)]
    struct StandIn {
        answers: Arc<Mutex<VecDeque<Answer>>>,
        holds: Arc<Mutex<Vec<u32>>>,
    }

    #[tonic::async_trait]
    impl WorkerService for StandIn {
        async fn hello(&self, _: Request<HelloRequest>) -> Result<Response<HelloResponse>, Status> {
            let answer = self.answers.lock().unwrap().pop_front();
            match answer.unwrap() {
                Answer::Accept => Ok(Response::new(HelloResponse::default())),
                Answer::Refuse(status) => Err(status),
                Answer::Nothing => pending().await,
            }
        }

        async fn wait(
            &self,
            request: Request<WaitRequest>,
        ) -> Result<Response<WaitResponse>, Status> {
            let hold_ms = request.into_inner().hold_ms;
            self.holds.lock().unwrap().push(hold_ms.div_ceil(1_000));
            self.hello(Request::new(HelloRequest {})).await?;
            Ok(Response::new(WaitResponse::default()))
        }

        async fn report(
            &self,
            _: Request<ReportRequest>,
        ) -> Result<Response<ReportResponse>, Status> {
            self.hello(Request::new(HelloRequest {})).await?;
            Ok(Response::new(ReportResponse::default()))
        }
    }

    struct Outcome {
        result: Result<(), CallError>,
        took: Duration,
        answers_left: usize,
    }

    async fn hello(url: String) -> (Result<(), CallError>, Duration) {
        let coordinator = Coordinator::at(url, "token").unwrap();
        let started = Instant::now();
        let result = coordinator
            .call(async |client| client.hello(HelloRequest {}).await)
            .await;
        (result.map(|_| ()), started.elapsed())
    }

    async fn serve(answers: impl IntoIterator<Item = Answer>) -> (String, StandIn) {
        let answers = Arc::new(Mutex::new(answers.into_iter().collect()));
        let holds = Arc::default();
        let stand_in = StandIn { answers, holds };
        let service = WorkerServiceServer::new(stand_in.clone());
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(Server::builder().serve_with_incoming(service, TcpIncoming::from(listener)));
        (url, stand_in)
    }

    async fn hello_answered_with(answers: impl IntoIterator<Item = Answer>) -> Outcome {
        let (url, stand_in) = serve(answers).await;
        let (result, took) = hello(url).await;
        let answers_left = stand_in.answers.lock().unwrap().len();
        Outcome {
            result,
            took,
            answers_left,
        }
    }

    fn printed(result: Result<(), CallError>) -> (String, u8) {
        let error = anyhow::Error::from(result.unwrap_err());
        (error.to_string(), exit_code(&error))
    }

    #[tokio::test(start_paused = true)]
    async fn a_connection_that_stays_refused_is_given_up_within_ninety_seconds() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        drop(listener);
        let (result, took) = hello(url.clone()).await;
        assert_eq!(took.as_secs(), UNTIL_THE_LAST_TRY.as_secs());
        let message = format!("could not reach the Coordinator at {url}/");
        assert_eq!(printed(result), (message, 3));
    }

    #[tokio::test(start_paused = true)]
    async fn a_connection_that_is_lost_is_tried_again_after_each_pause() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let started = Instant::now();
        let tries = Arc::new(Mutex::new(Vec::new()));
        let seen = Arc::clone(&tries);
        tokio::spawn(async move {
            loop {
                drop(listener.accept().await.unwrap());
                seen.lock().unwrap().push(started.elapsed().as_secs());
            }
        });
        let (result, _) = hello(url).await;
        assert_eq!(printed(result).1, 3);
        let mut tries = tries.lock().unwrap().clone();
        tries.dedup();
        assert_eq!(tries, [0, 1, 3, 7, 15, 30, 45, 60, 75]);
    }

    #[tokio::test(start_paused = true)]
    async fn try_again_is_tried_again_until_it_is_accepted() {
        let outcome = hello_answered_with([
            Answer::Refuse(RefusalReason::Stopping.status()),
            Answer::Refuse(Status::unavailable("a proxy's answer")),
            Answer::Accept,
        ])
        .await;
        outcome.result.unwrap();
        assert_eq!(outcome.took.as_secs(), 3);
    }

    #[tokio::test(start_paused = true)]
    async fn try_again_to_the_end_is_printed_and_exits_3() {
        let stopping = || Answer::Refuse(RefusalReason::Stopping.status());
        let outcome = hello_answered_with(iter::repeat_with(stopping).take(20)).await;
        assert_eq!(outcome.took.as_secs(), UNTIL_THE_LAST_TRY.as_secs());
        let expected = "refused: try again: the Coordinator is stopping";
        assert_eq!(printed(outcome.result), (expected.into(), 3));
    }

    async fn waited(url: String, hold: Duration) -> (Result<(), CallError>, u64) {
        let coordinator = Coordinator::at(url, "token").unwrap();
        let started = Instant::now();
        let result = coordinator.wait(1, hold).await;
        (result.map(|_| ()), started.elapsed().as_secs())
    }

    #[tokio::test(start_paused = true)]
    async fn a_wait_that_is_made_again_asks_for_the_time_that_is_left() {
        let stopping = || Answer::Refuse(RefusalReason::Stopping.status());
        let (url, stand_in) = serve([stopping(), stopping(), Answer::Accept]).await;
        let (result, took) = waited(url, HOLD).await;
        result.unwrap();
        assert_eq!(took, 3);
        assert_eq!(*stand_in.holds.lock().unwrap(), [100, 99, 97]);
    }

    #[tokio::test(start_paused = true)]
    async fn a_wait_is_tried_again_until_the_time_it_asked_for_is_up() {
        let stopping = || Answer::Refuse(RefusalReason::Stopping.status());
        let (url, stand_in) = serve(iter::repeat_with(stopping).take(20)).await;
        let (result, took) = waited(url, HOLD).await;
        assert_eq!(printed(result).1, 3);
        assert_eq!(took, 100);
        let expected = [100, 99, 97, 93, 85, 70, 55, 40, 25, 10, 1];
        assert_eq!(*stand_in.holds.lock().unwrap(), expected);
    }

    #[tokio::test(start_paused = true)]
    async fn a_wait_is_answered_when_the_coordinator_restarts_just_before_its_end() {
        let stopping = Answer::Refuse(RefusalReason::Stopping.status());
        let (url, _) = serve([stopping, Answer::Accept]).await;
        let (result, took) = waited(url, Duration::from_secs(1)).await;
        result.unwrap();
        assert_eq!(took, 1);
    }

    #[tokio::test(start_paused = true)]
    async fn a_wait_over_the_rate_is_not_made_again_before_the_time_it_was_told() {
        let (url, stand_in) = serve([too_many_calls(HOLD * 2), Answer::Accept]).await;
        let (result, took) = waited(url, HOLD).await;
        assert_eq!(printed(result).1, 1);
        assert_eq!(took, 0);
        assert_eq!(stand_in.answers.lock().unwrap().len(), 1);
    }

    #[tokio::test(start_paused = true)]
    async fn a_wait_may_take_half_a_minute_longer_than_its_hold() {
        let (url, stand_in) = serve([Answer::Nothing, Answer::Accept]).await;
        let (result, took) = waited(url, HOLD).await;
        assert_eq!(printed(result).1, 3);
        assert_eq!(took, 130);
        assert_eq!(stand_in.answers.lock().unwrap().len(), 1);
    }

    async fn fetched(url: String) -> (Result<(), CallError>, u64) {
        let coordinator = Coordinator::at(url, "token").unwrap();
        let started = Instant::now();
        let result = coordinator
            .call_that_fetches(async |client| client.hello(HelloRequest {}).await)
            .await;
        (result.map(|_| ()), started.elapsed().as_secs())
    }

    #[tokio::test(start_paused = true)]
    async fn a_failed_fetch_is_tried_again_while_another_can_end_in_time() {
        let failed = || Answer::Refuse(RefusalReason::NotFetched.status());
        let (url, _) = serve([failed(), failed(), Answer::Accept]).await;
        let (result, took) = fetched(url).await;
        result.unwrap();
        assert_eq!(took, 3);
        let (url, stand_in) = serve(iter::repeat_with(failed).take(20)).await;
        let (result, took) = fetched(url).await;
        let expected = "refused: try again: the Coordinator could not fetch the commit from this \
                        Sandbox";
        assert_eq!(printed(result), (expected.into(), 3));
        assert_eq!(took, 20);
        assert_eq!(stand_in.answers.lock().unwrap().len(), 14);
    }

    #[tokio::test(start_paused = true)]
    async fn a_call_that_fetches_is_given_ninety_seconds() {
        let (url, _) = serve([Answer::Nothing]).await;
        let (result, took) = fetched(url).await;
        assert_eq!(printed(result).1, 3);
        assert_eq!(took, 90);
    }

    #[tokio::test(start_paused = true)]
    async fn only_a_report_with_a_commit_keeps_time_for_a_fetch() {
        let commit = Some("a".repeat(40));
        for (commit, expected) in [(None, UNTIL_THE_LAST_TRY.as_secs()), (commit, 20)] {
            let stopping = || Answer::Refuse(RefusalReason::Stopping.status());
            let (url, _) = serve(iter::repeat_with(stopping).take(20)).await;
            let coordinator = Coordinator::at(url, "token").unwrap();
            let request = ReportRequest {
                commit,
                ..ReportRequest::default()
            };
            let started = Instant::now();
            let result = hand_in(&coordinator, &request).await;
            assert_eq!(printed(result.map(|_| ())).1, 3);
            assert_eq!(started.elapsed().as_secs(), expected);
        }
    }

    fn too_many_calls(wait: Duration) -> Answer {
        let refusal = Refusal::from(RefusalReason::TooManyCalls).after(wait);
        Answer::Refuse(refusal.status())
    }

    #[tokio::test(start_paused = true)]
    async fn a_call_over_the_rate_is_made_again_after_the_wait_it_was_told() {
        let outcome = hello_answered_with([
            too_many_calls(Duration::from_millis(1_250)),
            too_many_calls(Duration::from_secs(20)),
            Answer::Refuse(RefusalReason::Stopping.status()),
            Answer::Accept,
        ])
        .await;
        outcome.result.unwrap();
        assert_eq!(outcome.took.as_millis() / 10, 2_225);
    }

    #[tokio::test(start_paused = true)]
    async fn a_wait_past_ninety_seconds_is_not_begun() {
        let half_a_minute = Duration::from_secs(30);
        let answers = iter::repeat_with(|| too_many_calls(half_a_minute)).take(9);
        let outcome = hello_answered_with(answers).await;
        assert_eq!(outcome.took.as_secs(), 60);
        assert_eq!(outcome.answers_left, 6);
        let expected = "refused: rate: this Worker makes calls faster than it may: wait 30000 ms";
        assert_eq!(printed(outcome.result), (expected.into(), 1));
    }

    #[tokio::test(start_paused = true)]
    async fn a_call_made_once_is_not_made_again_whatever_the_answer() {
        for refusal in [
            too_many_calls(Duration::from_secs(1)),
            Answer::Refuse(RefusalReason::Stopping.status()),
        ] {
            let (url, stand_in) = serve([refusal, Answer::Accept]).await;
            let coordinator = Coordinator::at(url, "token").unwrap();
            let refused = coordinator
                .call_once_within(CALL_LIMIT, async |client| {
                    client.hello(HelloRequest {}).await
                })
                .await;
            assert!(matches!(refused, Err(CallError::Refused { .. })));
            assert_eq!(stand_in.answers.lock().unwrap().len(), 1);
        }
    }

    #[tokio::test(start_paused = true)]
    async fn any_other_refusal_is_printed_from_its_detail_and_not_tried_again() {
        let not_from_the_message = RefusalReason::NotProtobuf.status();
        let field = Refusal::of_field("task_id").status_saying("not shown");
        for (status, expected) in [
            (
                Status::unauthenticated("no token"),
                "refused: identity: no token",
            ),
            (
                Status::unimplemented("no call"),
                "refused: unknown call: no call",
            ),
            (
                Status::out_of_range("too long"),
                "refused: size: too long: shorten the text and make the call again",
            ),
            (
                RefusalReason::Version.status(),
                "refused: version: the Coordinator does not speak the protocol version of this \
                 call: the Worker must be recreated",
            ),
            (
                not_from_the_message,
                "refused: malformed: the request is not a valid protobuf message",
            ),
            (
                field,
                "refused: malformed: a field does not hold what it should: `task_id`",
            ),
            (
                RefusalReason::NotAllowed.status(),
                "refused: not allowed: this Worker may not name that Task or Attachment",
            ),
            (
                RefusalReason::NoTaskHeld.status(),
                "refused: out of order: this Worker holds no Task: `brig-worker next` asks for one",
            ),
            (
                RefusalReason::CoordinatorFailed.status(),
                "refused: Coordinator's fault: the Coordinator failed, and its log says why",
            ),
        ] {
            let outcome = hello_answered_with([Answer::Refuse(status), Answer::Accept]).await;
            assert_eq!(outcome.answers_left, 1, "{expected}");
            assert_eq!(printed(outcome.result), (expected.into(), 1));
        }
    }

    async fn calls_made_when_each_is_reset(reason: Reason) -> usize {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let calls = Arc::new(Mutex::new(0));
        let seen = Arc::clone(&calls);
        tokio::spawn(async move {
            loop {
                let (stream, _) = listener.accept().await.unwrap();
                let seen = Arc::clone(&seen);
                tokio::spawn(async move {
                    let mut connection = h2::server::handshake(stream).await.unwrap();
                    while let Some(Ok((_, mut answer))) = connection.accept().await {
                        *seen.lock().unwrap() += 1;
                        answer.send_reset(reason);
                    }
                });
            }
        });
        let (result, _) = hello(url).await;
        assert_eq!(printed(result).1, 3);
        *calls.lock().unwrap()
    }

    #[tokio::test(start_paused = true)]
    async fn a_call_that_is_reset_is_made_again_only_when_it_was_never_begun() {
        for reason in [Reason::INTERNAL_ERROR, Reason::CANCEL, Reason::NO_ERROR] {
            assert_eq!(calls_made_when_each_is_reset(reason).await, 1, "{reason}");
        }
        let calls = calls_made_when_each_is_reset(Reason::REFUSED_STREAM).await;
        assert!(calls >= 9, "{calls}");
    }

    #[tokio::test(start_paused = true)]
    async fn a_call_that_is_not_answered_in_time_is_not_made_again() {
        let outcome = hello_answered_with([Answer::Nothing, Answer::Accept]).await;
        assert_eq!(outcome.answers_left, 1);
        assert_eq!(outcome.took.as_secs(), CALL_LIMIT.as_secs());
        assert_eq!(printed(outcome.result).1, 3);
    }
}
