use std::error::Error;
use std::future::pending;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use brig_domain::Alert;
use jiff::{SignedDuration, Timestamp};
use tokio::sync::{Notify, OwnedMutexGuard};

use crate::command_line::run_filled_in;
use crate::workers::to_its_end;
use crate::{Clock, CommandError, CommandLine, Coordinator, StoreError, Update};

pub const REVIEW_NEEDED: &str = "review-needed";
pub const STUCK: &str = "worker-stuck";
pub const SILENT: &str = "worker-silent";
pub const TOKEN_CHECK_FAILED: &str = "token-check-failed";

const LIMIT: SignedDuration = SignedDuration::from_mins(10);
const LIMIT_OF_TOKEN_CHECKS: SignedDuration = SignedDuration::from_hours(1);
const BETWEEN_ALERTS: Duration = Duration::from_secs(1);
const TIME_OF_A_COMMAND: Duration = Duration::from_secs(10);
const TIME_FOR_THE_LAST_ONE: Duration = Duration::from_secs(1);
const LONGEST_BETWEEN_LOOKS: Duration = Duration::from_secs(60);

/// How the Alert command did when it last ran.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AlertCommandStanding {
    /// Alerts are off: the configuration has no command.
    Off,
    /// It has not run since the Coordinator started.
    NotRun,
    /// It worked.
    Worked,
    /// It did not work, and why. The reason holds nothing that the Alert said.
    Failed(String),
}

/// Why a sample Alert was not sent.
#[derive(Debug, thiserror::Error)]
pub enum TestAlertError {
    /// The configuration has no command for it.
    #[error("Alerts are off: `alert_command` in the configuration file is empty")]
    Off,
    /// The command did not work.
    #[error("{0}: `alert_command` in the configuration file is what sends an Alert")]
    Command(#[from] CommandError),
}

#[derive(Default)]
pub struct Alerts {
    may_be_one: Notify,
    last_ended_at: Arc<tokio::sync::Mutex<Option<Timestamp>>>,
    last_result: Mutex<Option<Result<(), String>>>,
}

type Turn = OwnedMutexGuard<Option<Timestamp>>;

#[derive(Debug, Clone)]
pub struct Cause {
    pub worker: i64,
    pub episode: Episode,
    pub last: Option<Recorded>,
    pub alert: Alert,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Episode {
    ReviewNeeded { verdict: i64 },
    Stuck { first_reason: i64 },
    Silent { quiet_period: i64 },
    TokenCheckFailed { count: i64, last_at: Timestamp },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Recorded {
    pub number: i64,
    pub at: Timestamp,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Due {
    Now,
    In(Duration),
    Never,
}

impl Alerts {
    pub fn look_again(&self) {
        self.may_be_one.notify_one();
    }

    fn last_result(&self) -> MutexGuard<'_, Option<Result<(), String>>> {
        self.last_result
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    async fn turn(&self, clock: &Clock) -> Turn {
        let turn = Arc::clone(&self.last_ended_at).lock_owned().await;
        if let Some(last_ended_at) = *turn {
            clock.sleep_since(last_ended_at, BETWEEN_ALERTS).await;
        }
        turn
    }
}

impl Episode {
    pub fn kind_and_number(self) -> (&'static str, i64) {
        match self {
            Self::ReviewNeeded { verdict } => (REVIEW_NEEDED, verdict),
            Self::Stuck { first_reason } => (STUCK, first_reason),
            Self::Silent { quiet_period } => (SILENT, quiet_period),
            Self::TokenCheckFailed { count, .. } => (TOKEN_CHECK_FAILED, count),
        }
    }
}

impl Cause {
    fn due(&self, now: Timestamp) -> Due {
        let (_, number) = self.episode.kind_and_number();
        let is_told = self.last.is_some_and(|last| last.number == number);
        if is_told {
            return Due::Never;
        }
        let told_at = self.last.map(|last| last.at);
        let left_of = |limit, at| time_left(told_at, limit, at);
        match self.episode {
            Episode::TokenCheckFailed { last_at, .. } => {
                let last_at = last_at.min(now);
                let is_out_of_date = now.duration_since(last_at) >= LIMIT_OF_TOKEN_CHECKS;
                let is_limited = [now, last_at]
                    .into_iter()
                    .any(|at| left_of(LIMIT_OF_TOKEN_CHECKS, at).is_some());
                if is_out_of_date || is_limited {
                    Due::Never
                } else {
                    Due::Now
                }
            }
            Episode::ReviewNeeded { .. } | Episode::Stuck { .. } | Episode::Silent { .. } => {
                left_of(LIMIT, now).map_or(Due::Now, Due::In)
            }
        }
    }
}

fn time_left(since: Option<Timestamp>, limit: SignedDuration, now: Timestamp) -> Option<Duration> {
    let passed = now.duration_since(since?);
    let left = (!passed.is_negative()).then(|| limit - passed)?;
    Duration::try_from(left).ok().filter(|left| !left.is_zero())
}

impl Coordinator {
    /// Sends a sample Alert, whatever was sent before it, and waits for the command to end. Once
    /// begun this runs to its end, also when the caller stops waiting for it.
    pub async fn test_alert(self: &Arc<Self>) -> Result<(), TestAlertError> {
        let command = self.config.alert_command.clone();
        let command = command.ok_or(TestAlertError::Off)?;
        let coordinator = Arc::clone(self);
        to_its_end(async move {
            let turn = coordinator.alerts.turn(&coordinator.clock).await;
            Ok(coordinator.send(&command, &Alert::Sample, turn).await?)
        })
        .await
    }

    pub(crate) fn alert_command_standing(&self) -> AlertCommandStanding {
        if self.config.alert_command.is_none() {
            return AlertCommandStanding::Off;
        }
        match &*self.alerts.last_result() {
            None => AlertCommandStanding::NotRun,
            Some(Ok(())) => AlertCommandStanding::Worked,
            Some(Err(reason)) => AlertCommandStanding::Failed(reason.clone()),
        }
    }

    pub(crate) async fn send_alerts(self: &Arc<Self>) -> ! {
        let Some(command) = &self.config.alert_command else {
            loop {
                pending::<()>().await;
            }
        };
        loop {
            let looked_at = self.clock.now();
            let until_next_look = match self.send_the_next_alert(command).await {
                Ok(None) => continue,
                Ok(Some(wait)) => wait,
                Err(error) => {
                    let error: &dyn Error = &error;
                    tracing::warn!(error, "could not look for what to tell the Operator");
                    LONGEST_BETWEEN_LOOKS
                }
            };
            tokio::select! {
                () = self.clock.sleep_since(looked_at, until_next_look) => {}
                () = self.alerts.may_be_one.notified() => {}
            }
        }
    }

    async fn send_the_next_alert(
        self: &Arc<Self>,
        command: &CommandLine,
    ) -> Result<Option<Duration>, StoreError> {
        let turn = self.alerts.turn(&self.clock).await;
        let silence = self.silence();
        let now = silence.now;
        let minutes = self.config.silent_after_minutes;
        let mut until_next_look = LONGEST_BETWEEN_LOOKS;
        for cause in self.store.causes_for_an_alert(&silence, minutes).await? {
            match cause.due(now) {
                Due::Never => {}
                Due::In(wait) => until_next_look = until_next_look.min(wait),
                Due::Now => {
                    let (coordinator, command) = (Arc::clone(self), command.clone());
                    let sent = to_its_end(async move {
                        coordinator.store.record_alert(&cause, now).await?;
                        let sent = coordinator.send(&command, &cause.alert, turn).await;
                        let (title, body) = (cause.alert.title(), cause.alert.body());
                        match sent {
                            Ok(()) => tracing::info!(title, body, "sent an Alert"),
                            Err(error) => {
                                tracing::warn!(title, body, %error, "an Alert was not sent");
                            }
                        }
                        Ok(())
                    });
                    return sent.await.map(|()| None);
                }
            }
        }
        Ok(Some(until_next_look))
    }

    async fn send(
        &self,
        command: &CommandLine,
        alert: &Alert,
        mut turn: Turn,
    ) -> Result<(), CommandError> {
        let body = alert.body_for(command.program());
        let values = [("{title}", alert.title()), ("{body}", &body)];
        let sent = run_filled_in(command, &values, TIME_OF_A_COMMAND, &self.clock).await;
        let before = self.alert_command_standing();
        *self.alerts.last_result() = Some(sent.as_ref().copied().map_err(ToString::to_string));
        if self.alert_command_standing() != before {
            self.feed.tell(Update::Status);
        }
        *turn = Some(self.clock.now());
        sent
    }

    pub(crate) async fn let_the_last_alert_go(&self) {
        tokio::select! {
            _ = self.alerts.last_ended_at.lock() => {}
            () = self.clock.sleep(TIME_FOR_THE_LAST_ONE) => {
                tracing::warn!("stopped before the Alert command ended");
            }
        }
    }
}

#[cfg(test)]
pub mod tests {
    use std::fs;
    use std::path::{Path, PathBuf};

    use brig_domain::{AttachmentLabel, Move, RefusalRowKind, TaskId, WorkerRemoval};
    use brig_proto::host::{EditTaskRequest, Priority};
    use rustix::process::{Pid, test_kill_process};
    use sqlx::query_as;
    use tempfile::TempDir;
    use tokio::task::{JoinHandle, yield_now};

    use super::*;
    use crate::attachments::tests::attach;
    use crate::claims::tests::{
        add, cancel, execute, live, made, next, pending as registered, release, served_as, start,
    };
    use crate::refusals::{Detail, Recorder};
    use crate::server::tests::Served;
    use crate::waiting::tests::say_stuck;
    use crate::{ClockHands, Config, Door};

    const SECOND: Duration = Duration::from_secs(1);
    const MINUTE: Duration = Duration::from_secs(60);
    const PATIENCE: Duration = Duration::from_secs(20);
    const BEGIN: Timestamp = Timestamp::constant(1_000_000, 0);

    const RECORDS: &str = r#"printf '%s: %s\n' "$1" "$2" >> "$0""#;

    fn sh(script: &str, file: &Path) -> CommandLine {
        CommandLine::new(
            "sh",
            &["-c", script, file.to_str().unwrap(), "{title}", "{body}"],
        )
    }

    pub trait Host: Sized {
        fn served(&self) -> &Served;
        async fn restarted(self, clock: Clock) -> Self;
    }

    impl Host for Served {
        fn served(&self) -> &Served {
            self
        }

        async fn restarted(self, clock: Clock) -> Self {
            self.restart_with(clock, async || {}).await
        }
    }

    pub struct Told<H = Served> {
        pub host: H,
        pub time: ClockHands,
        clock: Clock,
        directory: TempDir,
        seen: usize,
    }

    impl Told {
        pub async fn new() -> Self {
            Self::by(RECORDS).await
        }

        async fn by(script: &str) -> Self {
            Self::hosted(script, async |clock, config| served_as(clock, config).await).await
        }

        pub async fn holder(&self, name: &str) -> (i64, i64) {
            let coordinator = self.coordinator();
            add(coordinator, "web", Priority::Normal, &[]).await;
            let worker = live(coordinator, name).await;
            (worker, start(coordinator, worker).await)
        }
    }

    impl<H: Host> Told<H> {
        pub async fn hosted_by(host: impl AsyncFnOnce(Clock, Config) -> H) -> Self {
            Self::hosted(RECORDS, host).await
        }

        async fn hosted(script: &str, host: impl AsyncFnOnce(Clock, Config) -> H) -> Self {
            let directory = tempfile::tempdir().unwrap();
            let (time, clock) = Clock::set_at(BEGIN);
            let config = Config {
                alert_command: Some(sh(script, &directory.path().join("sent"))),
                ..Config::default()
            };
            Self {
                host: host(clock.clone(), config).await,
                time,
                clock,
                directory,
                seen: 0,
            }
        }

        pub fn coordinator(&self) -> &Arc<Coordinator> {
            &self.host.served().coordinator
        }

        fn file(&self) -> PathBuf {
            self.directory.path().join("sent")
        }

        pub fn sent(&self) -> Vec<String> {
            let sent = fs::read_to_string(self.file()).unwrap_or_default();
            sent.lines().map(Into::into).collect()
        }

        async fn look(&self) -> Option<Duration> {
            let coordinator = self.coordinator();
            let last_ended_at = *coordinator.alerts.last_ended_at.lock().await;
            let is_just_after_one = last_ended_at >= Some(self.clock.now());
            let command = coordinator.config.alert_command.as_ref().unwrap();
            let (looked, ()) = tokio::join!(coordinator.send_the_next_alert(command), async {
                if is_just_after_one {
                    self.time.pass(SECOND);
                }
            });
            looked.unwrap()
        }

        pub async fn new_ones(&mut self) -> Vec<String> {
            self.coordinator().write_refusals().await.unwrap();
            while self.look().await.is_none() {}
            let sent = self.sent().split_off(self.seen);
            self.seen += sent.len();
            sent
        }

        fn fails_the_token_check(&self, worker: i64) {
            let recorder = Recorder::new(Arc::clone(self.coordinator()), worker);
            recorder.record(RefusalRowKind::Identity, Detail::default());
        }

        pub async fn restart(self) -> Self {
            let clock = self.clock.clone();
            Self {
                host: self.host.restarted(clock).await,
                ..self
            }
        }

        async fn recorded(&self) -> Vec<(String, i64)> {
            query_as("SELECT kind, recorded_at_ms / 1000 FROM alerts ORDER BY id")
                .fetch_all(self.coordinator().store.pool())
                .await
                .unwrap()
        }
    }

    const STUCK_ADA: &str = "Brig: Worker stuck: ada · Look";
    const SILENT_ADA: &str = "Brig: Worker silent: ada · Look · no check-in for 15 minutes";
    const TOKEN_ADA: &str = "Brig: token check failed: ada";

    #[tokio::test]
    async fn being_stuck_is_told_once_however_often_it_is_said_and_again_after_it_ended() {
        let mut told = Told::new().await;
        let (ada, task) = told.holder("ada").await;
        assert_eq!(told.new_ones().await, [""; 0]);
        let coordinator = Arc::clone(told.coordinator());
        for reason in ["{title} -- <b>Mallory</b>", "And this"] {
            say_stuck(&coordinator, ada, task, reason).await.unwrap();
        }
        assert_eq!(told.new_ones().await, [STUCK_ADA]);
        say_stuck(&coordinator, ada, task, "More").await.unwrap();
        told.time.pass(60 * MINUTE);
        coordinator.check_in(ada).await.unwrap();
        assert_eq!(told.new_ones().await, [""; 0]);

        coordinator.resume(ada, TaskId(task)).await.unwrap();
        assert_eq!(told.new_ones().await, [""; 0]);
        say_stuck(&coordinator, ada, task, "Again").await.unwrap();
        assert_eq!(told.new_ones().await, [STUCK_ADA]);

        told.time.pass(10 * MINUTE);
        let plan = attach(&coordinator, ada, task, AttachmentLabel::Plan, "How").await;
        let plan = made(Move::Plan, task, plan.unwrap());
        coordinator.make_move(ada, plan).await.unwrap();
        say_stuck(&coordinator, ada, task, "Again").await.unwrap();
        assert_eq!(told.new_ones().await, [STUCK_ADA]);
    }

    #[tokio::test]
    async fn one_held_back_goes_out_when_the_limit_ends_if_it_is_still_so() {
        let mut told = Told::new().await;
        let (ada, task) = told.holder("ada").await;
        let coordinator = Arc::clone(told.coordinator());
        say_stuck(&coordinator, ada, task, "One").await.unwrap();
        assert_eq!(told.new_ones().await, [STUCK_ADA]);
        told.time.pass(2 * MINUTE + 59 * SECOND);
        coordinator.resume(ada, TaskId(task)).await.unwrap();
        say_stuck(&coordinator, ada, task, "Two").await.unwrap();
        assert_eq!(told.new_ones().await, [""; 0]);
        assert_eq!(told.look().await, Some(MINUTE));
        told.time.pass(6 * MINUTE + 30 * SECOND);
        assert_eq!(told.look().await, Some(30 * SECOND));
        told.time.pass(29 * SECOND);
        assert_eq!(told.new_ones().await, [""; 0]);
        told.time.pass(SECOND);
        assert_eq!(told.new_ones().await, [STUCK_ADA]);

        coordinator.resume(ada, TaskId(task)).await.unwrap();
        say_stuck(&coordinator, ada, task, "Three").await.unwrap();
        assert_eq!(told.new_ones().await, [""; 0]);
        coordinator.resume(ada, TaskId(task)).await.unwrap();
        told.time.pass(20 * MINUTE);
        coordinator.check_in(ada).await.unwrap();
        assert_eq!(told.new_ones().await, [""; 0]);
    }

    #[tokio::test]
    async fn being_stuck_ends_with_the_claim_and_the_worker() {
        let mut told = Told::new().await;
        let coordinator = Arc::clone(told.coordinator());
        for end in ["release", "cancel", "remove"] {
            let (worker, task) = told.holder(end).await;
            say_stuck(&coordinator, worker, task, "One").await.unwrap();
            match end {
                "release" => release(&coordinator, task).await.unwrap(),
                "cancel" => cancel(&coordinator, task).await.unwrap(),
                _ => {
                    let removal = WorkerRemoval {
                        name: end.parse().unwrap(),
                        is_forced: true,
                        id: None,
                    };
                    told.fails_the_token_check(worker);
                    let removed = coordinator.remove_worker(removal, Door::Socket).await;
                    coordinator
                        .free_worker_name(removed.unwrap().id)
                        .await
                        .unwrap();
                }
            }
            assert_eq!(told.new_ones().await, [""; 0], "{end}");
            if end == "release" {
                cancel(&coordinator, task).await.unwrap();
            }
        }
        let again = registered(&coordinator, "remove").await;
        assert_eq!(told.new_ones().await, [""; 0]);
        told.fails_the_token_check(again);
        let expected = ["Brig: token check failed: remove"];
        assert_eq!(told.new_ones().await, expected);
    }

    #[tokio::test]
    async fn a_silence_is_told_once_and_the_next_one_again() {
        let mut told = Told::new().await;
        let (ada, _) = told.holder("ada").await;
        let coordinator = Arc::clone(told.coordinator());
        told.time.pass(14 * MINUTE);
        assert_eq!(told.new_ones().await, [""; 0]);
        for _ in 0..2 {
            told.time.pass(15 * MINUTE);
            assert_eq!(told.new_ones().await, [SILENT_ADA]);
            told.time.pass(60 * MINUTE);
            assert_eq!(told.new_ones().await, [""; 0]);
            coordinator.check_in(ada).await.unwrap();
            assert_eq!(told.new_ones().await, [""; 0]);
        }
    }

    #[tokio::test]
    async fn a_silence_is_the_same_one_after_a_restart_or_a_sleep() {
        let mut told = Told::new().await;
        told.holder("ada").await;
        told.time.pass(15 * MINUTE);
        assert_eq!(told.new_ones().await, [SILENT_ADA]);
        told = told.restart().await;
        assert_eq!(told.new_ones().await, [""; 0]);
        told.time.pass(20 * MINUTE);
        assert_eq!(told.new_ones().await, [""; 0]);
        told.time.sleep(600 * MINUTE);
        assert_eq!(told.new_ones().await, [""; 0]);
        told.time.pass(20 * MINUTE);
        assert_eq!(told.new_ones().await, [""; 0]);
    }

    #[tokio::test]
    async fn nobody_is_told_to_be_silent_just_after_a_start_or_a_wake() {
        let mut told = Told::new().await;
        for name in ["ada", "grace", "linus"] {
            told.holder(name).await;
        }
        told.time.pass(5 * MINUTE);
        told.time.sleep(600 * MINUTE);
        assert_eq!(told.new_ones().await, [""; 0]);
        told.time.pass(14 * MINUTE);
        assert_eq!(told.new_ones().await, [""; 0]);
        told = told.restart().await;
        told.time.pass(14 * MINUTE);
        assert_eq!(told.new_ones().await, [""; 0]);
        told.time.pass(MINUTE);
        assert_eq!(told.new_ones().await.len(), 3);
    }

    #[tokio::test]
    async fn a_check_in_whose_caller_went_away_once_it_was_stored_counts_as_heard() {
        let mut told = Told::new().await;
        let (ada, _) = told.holder("ada").await;
        let coordinator = Arc::clone(told.coordinator());
        for quiet in [20 * MINUTE, 15 * MINUTE] {
            told.time.pass(quiet);
            let now = coordinator.clock.now();
            coordinator.store.check_in(ada, now).await.unwrap();
            assert!(coordinator.silence().is_silent(ada));
            assert_eq!(told.new_ones().await, [""; 0]);
            assert!(!coordinator.silence().is_silent(ada));
            told.time.pass(14 * MINUTE);
            assert_eq!(told.new_ones().await, [""; 0]);
            told.time.pass(MINUTE);
            assert_eq!(told.new_ones().await, [SILENT_ADA]);
        }
    }

    #[tokio::test]
    async fn a_worker_cut_off_while_it_says_that_it_is_stuck_was_heard() {
        let mut told = Told::new().await;
        let (ada, task) = told.holder("ada").await;
        let coordinator = Arc::clone(told.coordinator());
        let mut updates = coordinator.updates();
        told.time.pass(14 * MINUTE);
        tokio::select! {
            biased;
            _ = say_stuck(&coordinator, ada, task, "Which key?") => panic!("it was not cut off"),
            () = async {} => {}
        }
        assert_eq!(updates.next().await, Some(Update::Task(TaskId(task))));
        assert_eq!(told.new_ones().await, [STUCK_ADA]);
        told.time.pass(14 * MINUTE);
        assert_eq!(told.new_ones().await, [""; 0]);
        told.time.pass(MINUTE);
        assert_eq!(told.new_ones().await, [SILENT_ADA]);
    }

    #[tokio::test]
    async fn a_failed_token_check_is_told_at_most_once_an_hour() {
        let mut told = Told::new().await;
        let ada = registered(told.coordinator(), "ada").await;
        for _ in 0..1_000 {
            told.fails_the_token_check(ada);
        }
        assert_eq!(told.new_ones().await, [TOKEN_ADA]);
        for _ in 0..59 {
            told.time.pass(MINUTE);
            told.fails_the_token_check(ada);
            assert_eq!(told.new_ones().await, [""; 0]);
        }
        told.time.pass(2 * MINUTE);
        assert_eq!(told.new_ones().await, [""; 0]);
        told.fails_the_token_check(ada);
        assert_eq!(told.new_ones().await, [TOKEN_ADA]);
        assert_eq!(told.recorded().await.len(), 2);
    }

    #[tokio::test]
    async fn a_failure_written_just_after_its_alert_raises_no_second_one() {
        let told = Told::new().await;
        let ada = registered(told.coordinator(), "ada").await;
        told.fails_the_token_check(ada);
        told.coordinator().write_refusals().await.unwrap();
        told.fails_the_token_check(ada);
        told.time.pass(SECOND);
        while told.look().await.is_none() {}
        assert_eq!(told.sent(), [TOKEN_ADA]);
        told.time.pass(MINUTE);
        told.coordinator().write_refusals().await.unwrap();
        for _ in 0..3 {
            told.time.pass(30 * MINUTE);
            assert!(told.look().await.is_some());
        }
        assert_eq!(told.sent(), [TOKEN_ADA]);
    }

    #[tokio::test]
    async fn a_restart_repeats_nothing_loses_nothing_and_keeps_the_limits() {
        let mut told = Told::new().await;
        let (ada, task) = told.holder("ada").await;
        say_stuck(told.coordinator(), ada, task, "One")
            .await
            .unwrap();
        told.fails_the_token_check(ada);
        assert_eq!(told.new_ones().await, [STUCK_ADA, TOKEN_ADA]);
        let coordinator = told.coordinator();
        coordinator.resume(ada, TaskId(task)).await.unwrap();
        say_stuck(coordinator, ada, task, "Two").await.unwrap();
        let (grace, other) = told.holder("grace").await;
        say_stuck(told.coordinator(), grace, other, "One")
            .await
            .unwrap();
        told.fails_the_token_check(grace);
        told = told.restart().await;
        told.fails_the_token_check(ada);
        let of_grace = [
            "Brig: Worker stuck: grace · Look",
            "Brig: token check failed: grace",
        ];
        assert_eq!(told.new_ones().await, of_grace);
        told.time.pass(10 * MINUTE);
        assert_eq!(told.new_ones().await, [STUCK_ADA]);
    }

    #[tokio::test]
    async fn a_coordinator_that_ends_after_the_record_does_not_send_it_later() {
        let mut told = Told::new().await;
        let (ada, task) = told.holder("ada").await;
        let coordinator = told.coordinator();
        say_stuck(coordinator, ada, task, "One").await.unwrap();
        let (store, silence) = (&coordinator.store, coordinator.silence());
        let causes = store.causes_for_an_alert(&silence, 15).await.unwrap();
        store.record_alert(&causes[0], silence.now).await.unwrap();
        told = told.restart().await;
        assert_eq!(told.new_ones().await, [""; 0]);
    }

    #[tokio::test]
    async fn what_cannot_be_recorded_is_not_sent_before_it_can() {
        let mut told = Told::new().await;
        let (ada, task) = told.holder("ada").await;
        let coordinator = Arc::clone(told.coordinator());
        say_stuck(&coordinator, ada, task, "One").await.unwrap();
        let refused = "CREATE TRIGGER no BEFORE INSERT ON alerts
                       BEGIN SELECT raise(ABORT, 'no'); END";
        execute(&coordinator, refused).await;
        let command = coordinator.config.alert_command.as_ref().unwrap();
        assert!(coordinator.send_the_next_alert(command).await.is_err());
        assert_eq!(told.sent(), [""; 0]);
        execute(&coordinator, "DROP TRIGGER no").await;
        assert_eq!(told.new_ones().await, [STUCK_ADA]);
    }

    #[tokio::test]
    async fn a_command_that_fails_is_not_tried_again() {
        for (script, reason) in [
            ("exit 3", "`sh` failed with exit status: 3"),
            ("kill -9 $$", "`sh` failed with signal: 9 (SIGKILL)"),
        ] {
            let mut told = Told::by(script).await;
            let coordinator = Arc::clone(told.coordinator());
            assert_eq!(
                coordinator.status().alert_command,
                AlertCommandStanding::NotRun
            );
            let (ada, task) = told.holder("ada").await;
            say_stuck(&coordinator, ada, task, "One").await.unwrap();
            told.new_ones().await;
            let failed = AlertCommandStanding::Failed(reason.into());
            assert_eq!(coordinator.status().alert_command, failed);
            told.time.pass(20 * MINUTE);
            coordinator.check_in(ada).await.unwrap();
            told.new_ones().await;
            assert_eq!(told.recorded().await, [(STUCK.into(), 1_000_000)]);
        }
    }

    #[tokio::test]
    async fn a_command_that_hangs_is_killed_with_what_it_started() {
        let told = Told::by("sleep 600 & echo $! > \"$0\"; echo $$ >> \"$0\"; wait").await;
        let coordinator = Arc::clone(told.coordinator());
        let testing = tokio::spawn(async move { coordinator.test_alert().await });
        let pids = soon(async || {
            let pids: Vec<i32> = told
                .sent()
                .iter()
                .filter_map(|pid| pid.parse().ok())
                .collect();
            (pids.len() == 2).then_some(pids)
        })
        .await;
        assert!(pids.iter().all(|&pid| is_there(pid)));
        told.time.pass(9 * SECOND);
        yield_now().await;
        assert!(!testing.is_finished());
        told.time.pass(SECOND);
        let failed = testing.await.unwrap().unwrap_err().to_string();
        let expected = "`sh` did not end within 10 seconds and was stopped: `alert_command` in \
                        the configuration file is what sends an Alert";
        assert_eq!(failed, expected);
        soon(async || (!pids.iter().any(|&pid| is_there(pid))).then_some(())).await;
    }

    fn is_there(pid: i32) -> bool {
        let stat = fs::read_to_string(format!("/proc/{pid}/stat")).unwrap_or_default();
        let is_dead = stat.contains(") Z ");
        test_kill_process(Pid::from_raw(pid).unwrap()).is_ok() && !is_dead
    }

    async fn soon<T>(check: impl AsyncFn() -> Option<T>) -> T {
        let real_time = Clock::system();
        let found = async {
            loop {
                if let Some(found) = check().await {
                    return found;
                }
                real_time.sleep(Duration::from_millis(2)).await;
            }
        };
        tokio::select! {
            found = found => found,
            () = real_time.sleep(PATIENCE) => panic!("it did not happen"),
        }
    }

    #[tokio::test]
    async fn a_missing_command_and_none_say_so() {
        for (command, standing, refusal) in [
            (
                Some(CommandLine::new("/nowhere/notify", &["{title}"])),
                AlertCommandStanding::Failed(
                    "could not start `/nowhere/notify`: No such file or directory (os error 2)"
                        .into(),
                ),
                "could not start `/nowhere/notify`: No such file or directory (os error 2): \
                 `alert_command` in the configuration file is what sends an Alert",
            ),
            (
                None,
                AlertCommandStanding::Off,
                "Alerts are off: `alert_command` in the configuration file is empty",
            ),
        ] {
            let config = Config {
                alert_command: command,
                ..Config::default()
            };
            let served = served_as(Clock::system(), config).await;
            let refused = served.coordinator.test_alert().await.unwrap_err();
            assert_eq!(refused.to_string(), refusal);
            assert_eq!(served.coordinator.status().alert_command, standing);
        }
    }

    #[tokio::test]
    async fn a_change_of_whether_the_command_works_is_told_once() {
        let directory = tempfile::tempdir().unwrap();
        let file = directory.path().join("works");
        let config = Config {
            alert_command: Some(sh(r#"test -e "$0""#, &file)),
            ..Config::default()
        };
        let served = served_as(Clock::system(), config).await;
        let coordinator = &served.coordinator;
        let mut updates = coordinator.updates();
        let clock = Clock::system();
        let mut is_told = async || {
            tokio::select! {
                biased;
                update = updates.next() => update == Some(Update::Status),
                () = clock.sleep(Duration::from_millis(50)) => false,
            }
        };
        coordinator.test_alert().await.unwrap_err();
        assert!(is_told().await);
        coordinator.test_alert().await.unwrap_err();
        assert!(!is_told().await);
        fs::write(&file, "").unwrap();
        coordinator.test_alert().await.unwrap();
        assert!(is_told().await);
    }

    #[tokio::test]
    async fn every_argument_is_plain_text_with_nothing_read_by_a_shell() {
        let told = Told::new().await;
        let (ada, task) = told.holder("ada").await;
        let coordinator = told.coordinator();
        say_stuck(coordinator, ada, task, "{body}").await.unwrap();
        release(coordinator, task).await.unwrap();
        let title = "--icon=x {title} {body} $(touch gone) `x` \"'; exit 1";
        let edit = EditTaskRequest {
            id: task,
            title: Some(title.into()),
            ..Default::default()
        };
        let edit = edit.try_into().unwrap();
        coordinator.edit_task(&edit, Door::Socket).await.unwrap();
        next(coordinator, ada).await.unwrap();
        say_stuck(coordinator, ada, task, "{body}").await.unwrap();
        while told.look().await.is_none() {}
        assert_eq!(told.sent(), [format!("Brig: Worker stuck: ada · {title}")]);
    }

    pub struct Watching<H = Served> {
        pub told: Told<H>,
        loops: [JoinHandle<()>; 2],
    }

    impl<H: Host> Watching<H> {
        pub fn of(told: Told<H>) -> Self {
            let [sends, watches] = [(); 2].map(|()| Arc::clone(told.coordinator()));
            let loops = [
                tokio::spawn(async move { sends.send_alerts().await }),
                tokio::spawn(async move { watches.watch_for_silence().await }),
            ];
            Self { told, loops }
        }

        pub async fn until(&self, expected: &[&str]) {
            soon(async || {
                assert!(!self.loops.iter().any(JoinHandle::is_finished));
                self.has_ended(expected.len() - 1).then_some(())
            })
            .await;
            assert_eq!(self.told.sent(), expected);
        }

        fn has_ended(&self, after: usize) -> bool {
            let is_sent = self.told.sent().len() > after;
            is_sent
                && self
                    .told
                    .coordinator()
                    .alerts
                    .last_result()
                    .take()
                    .is_some()
        }
    }

    #[tokio::test]
    async fn each_goes_out_when_it_happens_and_a_second_after_the_one_before() {
        let told = Told::new().await;
        let (ada, task) = told.holder("ada").await;
        let watching = Watching::of(told);
        let coordinator = watching.told.coordinator();
        say_stuck(coordinator, ada, task, "One").await.unwrap();
        watching.until(&[STUCK_ADA]).await;
        watching.told.fails_the_token_check(ada);
        coordinator.write_refusals().await.unwrap();
        watching.told.time.pass(Duration::from_millis(999));
        Clock::system().sleep(Duration::from_millis(50)).await;
        assert_eq!(watching.told.sent(), [STUCK_ADA]);
        watching.told.time.pass(Duration::from_millis(1));
        watching.until(&[STUCK_ADA, TOKEN_ADA]).await;
        watching.told.time.pass(15 * MINUTE);
        watching.until(&[STUCK_ADA, TOKEN_ADA, SILENT_ADA]).await;
    }

    #[tokio::test]
    async fn the_end_of_a_limit_needs_nobody_to_ask() {
        let told = Told::new().await;
        let (ada, task) = told.holder("ada").await;
        let watching = Watching::of(told);
        let coordinator = watching.told.coordinator();
        say_stuck(coordinator, ada, task, "One").await.unwrap();
        watching.until(&[STUCK_ADA]).await;
        coordinator.resume(ada, TaskId(task)).await.unwrap();
        say_stuck(coordinator, ada, task, "Two").await.unwrap();
        for _ in 0..10 {
            assert_eq!(watching.told.sent(), [STUCK_ADA]);
            watching.told.time.pass(MINUTE);
            yield_now().await;
        }
        watching.until(&[STUCK_ADA; 2]).await;
    }

    #[tokio::test]
    async fn a_caller_that_goes_away_at_any_moment_still_has_what_it_said_told() {
        const CALLERS: usize = 60;
        let told = Told::new().await;
        let (ada, task) = told.holder("ada").await;
        let watching = Watching::of(told);
        let coordinator = watching.told.coordinator();
        for patience in 0..CALLERS {
            let before = watching.told.sent().len();
            let goes_away = async {
                for _ in 0..patience {
                    yield_now().await;
                }
            };
            tokio::select! {
                biased;
                said = say_stuck(coordinator, ada, task, "One") => said.unwrap(),
                () = goes_away => {}
            }
            soon(async || watching.has_ended(before).then_some(())).await;
            coordinator.resume(ada, TaskId(task)).await.unwrap();
            watching.told.time.pass(11 * MINUTE);
            coordinator.check_in(ada).await.unwrap();
        }
        assert_eq!(watching.told.sent(), [STUCK_ADA; CALLERS]);
    }

    #[test]
    fn a_clock_that_was_set_back_holds_nothing_up() {
        let cause = |episode, number, at| Cause {
            worker: 1,
            episode,
            last: Some(Recorded { number, at }),
            alert: Alert::Sample,
        };
        let later = BEGIN + 1_000 * MINUTE;
        let stuck = Episode::Stuck { first_reason: 2 };
        assert_eq!(cause(stuck, 1, later).due(BEGIN), Due::Now);
        assert_eq!(cause(stuck, 2, later).due(BEGIN), Due::Never);
        let (count, last_at) = (2, later);
        let failed = Episode::TokenCheckFailed { count, last_at };
        assert_eq!(cause(failed, 1, later).due(BEGIN), Due::Now);
        assert_eq!(cause(failed, 2, later).due(BEGIN), Due::Never);
    }

    #[tokio::test]
    async fn failed_token_checks_are_told_as_ever_after_the_clock_was_set_back() {
        let mut told = Told::new().await;
        let ada = registered(told.coordinator(), "ada").await;
        told.fails_the_token_check(ada);
        assert_eq!(told.new_ones().await, [TOKEN_ADA]);
        told.time.correct(BEGIN - 300 * MINUTE);
        assert_eq!(told.new_ones().await, [""; 0]);
        for _ in 0..3 {
            told.fails_the_token_check(ada);
            assert_eq!(told.new_ones().await, [TOKEN_ADA]);
            told.time.pass(30 * MINUTE);
            assert_eq!(told.new_ones().await, [""; 0]);
            told.time.pass(30 * MINUTE);
        }
    }

    #[tokio::test]
    async fn what_begins_while_nothing_else_is_due_is_told_at_once() {
        let told = Told::new().await;
        let (ada, _) = told.holder("ada").await;
        let watching = Watching::of(told);
        let (told, real_time) = (&watching.told, Clock::system());
        let to_settle = Duration::from_millis(50);
        real_time.sleep(to_settle).await;
        told.fails_the_token_check(ada);
        told.coordinator().write_refusals().await.unwrap();
        watching.until(&[TOKEN_ADA]).await;
        told.time.pass(SECOND);
        told.time.pass(14 * MINUTE + 29 * SECOND);
        real_time.sleep(to_settle).await;
        told.time.pass(30 * SECOND);
        watching.until(&[TOKEN_ADA, SILENT_ADA]).await;
    }

    #[tokio::test]
    async fn a_failure_of_more_than_an_hour_ago_is_not_told() {
        let mut told = Told::new().await;
        let ada = registered(told.coordinator(), "ada").await;
        told.fails_the_token_check(ada);
        told.coordinator().write_refusals().await.unwrap();
        told.time.pass(60 * MINUTE);
        assert_eq!(told.new_ones().await, [""; 0]);
    }
}
