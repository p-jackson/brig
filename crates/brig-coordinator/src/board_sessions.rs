use std::error::Error;
use std::net::SocketAddr;
use std::sync::Arc;

use brig_domain::{BoardSecret, BoardSecretHash};
use jiff::{SignedDuration, Timestamp};
use tokio::sync::Mutex;

use crate::command_line::run_with;
use crate::{CommandError, Coordinator, StoreError, Update};

const A_LINK_LASTS: SignedDuration = SignedDuration::from_secs(60);
const HTTP_PORT: u16 = 80;

const A_SESSION_LASTS: SignedDuration = SignedDuration::from_hours(30 * 24);

/// The path of the board's page that a one-time link leads to. The secret follows it as the
/// fragment, which a browser sends to nobody.
pub const BOARD_SIGN_IN_PATH: &str = "/sign-in";

/// Why the Operator's browser was not opened on the board.
#[derive(Debug, thiserror::Error)]
pub enum OpenBoardError {
    /// The operating system gave no random bits to make a link of.
    #[error("could not make a link to the board")]
    Link(#[from] getrandom::Error),
    /// The command that opens the browser did not.
    #[error("could not open the browser: {0}")]
    Browser(#[from] CommandError),
}

/// Why a one-time link did not start a board session, when the link itself was good.
#[derive(Debug, thiserror::Error)]
pub enum RedeemBoardLinkError {
    /// The operating system gave no random bits to make a session of.
    #[error("could not make a board session")]
    Session(#[from] getrandom::Error),
    /// The database failed.
    #[error(transparent)]
    Store(#[from] StoreError),
}

#[derive(Default)]
pub struct BoardLinks(Mutex<Vec<Link>>);

struct Link {
    secret: BoardSecretHash,
    made_at: Timestamp,
}

impl Coordinator {
    /// Where the board is, as a browser names it in an `Origin` header.
    #[must_use]
    pub fn board_origin(&self) -> String {
        origin(self.board_address)
    }

    /// The port the board is on.
    #[must_use]
    pub fn board_port(&self) -> u16 {
        self.board_address.port()
    }

    /// Opens the Operator's browser on a new one-time link to the board. The link goes to the
    /// browser and to nobody else.
    pub async fn open_board(&self) -> Result<(), OpenBoardError> {
        let secret = new_secret()?;
        let link = format!(
            "{}{BOARD_SIGN_IN_PATH}#{}",
            self.board_origin(),
            secret.as_str()
        );
        let mut links = self.board_links.0.lock().await;
        let now = self.clock.now();
        links.retain(|link| link.works_at(now));
        links.push(Link {
            secret: secret.hash(),
            made_at: now,
        });
        drop(links);
        let browser = &self.config.browser_command;
        Ok(run_with(browser, &link, &self.clock).await?)
    }

    /// Starts a board session in exchange for the secret of a one-time link. None when the link
    /// is unknown, was used before or is too old. Only the board calls this.
    pub async fn redeem_board_link(
        &self,
        shown: &str,
    ) -> Result<Option<BoardSecret>, RedeemBoardLinkError> {
        let shown = BoardSecretHash::of(shown);
        let mut links = self.board_links.0.lock().await;
        let now = self.clock.now();
        links.retain(|link| link.works_at(now));
        let Some(position) = links.iter().position(|link| link.secret == shown) else {
            return Ok(None);
        };
        links.swap_remove(position);
        let session = new_secret()?;
        self.store.start_board_session(&session.hash(), now).await?;
        tracing::info!("a board session has started");
        Ok(Some(session))
    }

    /// Whether a browser showed the secret of a board session. That is a use of it, so the
    /// session lasts for another 30 days. A use that cannot be written down is logged, and the
    /// session is still good.
    pub async fn use_board_session(&self, shown: &str) -> Result<bool, StoreError> {
        let secret = BoardSecretHash::of(shown);
        let used = self
            .store
            .use_board_session(&secret, self.clock.now(), A_SESSION_LASTS)
            .await;
        if let Err(error) = &used {
            let error: &dyn Error = error;
            tracing::error!(error, "a use of a board session could not be recorded");
        }
        match used {
            Ok(is_one) => Ok(is_one),
            Err(_) => self.is_board_session(shown).await,
        }
    }

    /// Whether this is still the secret of a board session. Asking is not a use of it.
    pub async fn is_board_session(&self, shown: &str) -> Result<bool, StoreError> {
        let shown = BoardSecretHash::of(shown);
        self.store
            .is_board_session(&shown, self.clock.now(), A_SESSION_LASTS)
            .await
    }

    /// Ends every board session, and every one-time link that was not redeemed. Once begun this runs
    /// to its end, also when the caller stops waiting for it.
    pub async fn end_board_sessions(self: &Arc<Self>) -> Result<(), StoreError> {
        self.to_its_end(|coordinator| async move {
            let mut links = coordinator.board_links.0.lock().await;
            links.clear();
            let at = coordinator.clock.now();
            coordinator.store.end_board_sessions(at).await?;
            drop(links);
            tracing::info!("every board session has ended");
            coordinator.tell(Update::BoardSessions);
            Ok(())
        })
        .await
    }
}

impl Link {
    fn works_at(&self, now: Timestamp) -> bool {
        let age = now.duration_since(self.made_at);
        (SignedDuration::ZERO..A_LINK_LASTS).contains(&age)
    }
}

fn new_secret() -> Result<BoardSecret, getrandom::Error> {
    let mut bits = [0; 32];
    getrandom::fill(&mut bits)?;
    Ok(BoardSecret::from_random_bits(bits))
}

fn origin(address: SocketAddr) -> String {
    if address.port() == HTTP_PORT {
        format!("http://{}", address.ip())
    } else {
        format!("http://{address}")
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::Path;
    use std::time::Duration;

    use sqlx::{query, query_scalar};
    use tempfile::TempDir;

    use super::*;
    use crate::server::tests::Served;
    use crate::{Clock, ClockHands, CommandLine, Config};

    const MINUTE: Duration = Duration::from_secs(60);

    fn command(words: &[&str]) -> CommandLine {
        let words: Vec<_> = words.iter().map(|&word| word.to_owned()).collect();
        words.try_into().unwrap()
    }

    fn browser(opened: &Path) -> CommandLine {
        let script = r#"[ $# = 1 ] && printf '%s' "$1" > "$0""#;
        command(&["sh", "-c", script, opened.to_str().unwrap()])
    }

    struct Board {
        served: Served,
        time: ClockHands,
        clock: Clock,
        directory: TempDir,
    }

    impl Board {
        async fn new() -> Self {
            let directory = tempfile::tempdir().unwrap();
            let (time, clock) = Clock::set_at(Timestamp::UNIX_EPOCH);
            let config = Config {
                browser_command: browser(&directory.path().join("opened")),
                ..Config::default()
            };
            Self {
                served: Served::configured(clock.clone(), config).await,
                time,
                clock,
                directory,
            }
        }

        fn coordinator(&self) -> &Arc<Coordinator> {
            &self.served.coordinator
        }

        fn pass(&self, time: Duration) {
            self.time.pass(time);
        }

        async fn link(&self) -> String {
            self.coordinator().open_board().await.unwrap();
            let link = fs::read_to_string(self.directory.path().join("opened")).unwrap();
            let start = format!("{}/sign-in#", self.coordinator().board_origin());
            link.strip_prefix(&start).unwrap().to_owned()
        }

        async fn redeem(&self, shown: &str) -> Option<String> {
            let session = self.coordinator().redeem_board_link(shown).await.unwrap();
            session.map(|session| session.as_str().to_owned())
        }

        async fn session(&self) -> String {
            self.redeem(&self.link().await).await.unwrap()
        }

        async fn uses(&self, session: &str) -> bool {
            let coordinator = self.coordinator();
            let is_one = coordinator.is_board_session(session).await.unwrap();
            let is_used = coordinator.use_board_session(session).await.unwrap();
            assert_eq!(is_one, is_used);
            is_used
        }
    }

    #[tokio::test]
    async fn a_link_works_once() {
        let board = Board::new().await;
        let (first, second) = (board.link().await, board.link().await);
        assert_ne!(first, second);
        for shown in ["", &first.to_uppercase(), &first[1..]] {
            assert_eq!(board.redeem(shown).await, None);
        }
        for link in [first, second] {
            let session = board.redeem(&link).await.unwrap();
            assert_ne!(session, link);
            assert!(board.uses(&session).await);
            assert!(!board.uses(&link).await);
            assert_eq!(board.redeem(&link).await, None);
        }
    }

    #[tokio::test]
    async fn a_link_works_for_a_minute() {
        let board = Board::new().await;
        let link = board.link().await;
        board.pass(Duration::from_millis(59_999));
        assert!(board.redeem(&link).await.is_some());
        let link = board.link().await;
        board.pass(MINUTE);
        assert_eq!(board.redeem(&link).await, None);
    }

    #[tokio::test]
    async fn a_link_from_before_the_clock_was_set_back_does_not_work() {
        let board = Board::new().await;
        board.pass(MINUTE);
        let link = board.link().await;
        board.time.correct(Timestamp::UNIX_EPOCH);
        assert_eq!(board.redeem(&link).await, None);
    }

    #[tokio::test]
    async fn a_session_is_good_while_its_uses_cannot_be_written_down() {
        let board = Board::new().await;
        let session = board.session().await;
        query(
            "CREATE TRIGGER full BEFORE UPDATE ON board_sessions
             BEGIN SELECT RAISE(FAIL, 'the disk is full'); END",
        )
        .execute(board.coordinator().store.pool())
        .await
        .unwrap();
        assert!(board.uses(&session).await);
        assert!(!board.uses("another").await);
        board.pass(Duration::from_hours(30 * 24));
        assert!(!board.uses(&session).await);
    }

    #[tokio::test]
    async fn a_session_lasts_30_days_from_its_last_use() {
        let board = Board::new().await;
        let session = board.session().await;
        let nearly = Duration::from_millis(30 * 86_400_000 - 1);
        for _ in 0..2 {
            board.pass(nearly);
            assert!(board.uses(&session).await);
        }
        board.pass(nearly);
        let coordinator = board.coordinator();
        assert!(coordinator.is_board_session(&session).await.unwrap());
        board.pass(Duration::from_millis(1));
        assert!(!board.uses(&session).await);
    }

    #[tokio::test]
    async fn only_the_hash_of_a_session_is_stored() {
        let board = Board::new().await;
        let session = board.session().await;
        let stored: Vec<Vec<u8>> = query_scalar("SELECT secret_hash FROM board_sessions")
            .fetch_all(board.coordinator().store.pool())
            .await
            .unwrap();
        assert_eq!(stored, [BoardSecretHash::of(&session).as_bytes()]);
    }

    #[tokio::test]
    async fn a_session_survives_a_restart_and_a_link_does_not() {
        let mut board = Board::new().await;
        let session = board.session().await;
        let link = board.link().await;
        let clock = board.clock.clone();
        board.served = board.served.restart_with(clock, async || {}).await;
        assert!(board.uses(&session).await);
        assert_eq!(board.redeem(&link).await, None);
    }

    #[tokio::test]
    async fn signing_out_ends_every_session_and_every_link() {
        let board = Board::new().await;
        let sessions = [board.session().await, board.session().await];
        let link = board.link().await;
        let mut updates = board.coordinator().updates();
        board.coordinator().end_board_sessions().await.unwrap();
        assert_eq!(updates.next().await, Some(Update::BoardSessions));
        for session in sessions {
            assert!(!board.uses(&session).await);
        }
        assert_eq!(board.redeem(&link).await, None);
        assert!(board.uses(&board.session().await).await);
    }

    #[tokio::test]
    async fn a_browser_that_does_not_open_is_an_error_without_the_link() {
        for (words, expected) in [
            (
                &["/no/such/browser"][..],
                "could not open the browser: could not start `/no/such/browser`: ",
            ),
            (
                &["sh", "-c", "exit 3"],
                "could not open the browser: `sh` failed with exit status: 3",
            ),
        ] {
            let config = Config {
                browser_command: command(words),
                ..Config::default()
            };
            let served = Served::configured(Clock::system(), config).await;
            let error = served.coordinator.open_board().await.unwrap_err();
            let words = format!("{error} {error:?}");
            assert!(words.starts_with(expected), "{words}");
            assert!(!words.contains('#'), "{words}");
        }
    }

    #[tokio::test]
    async fn a_browser_that_stays_in_the_foreground_is_not_waited_for() {
        let (time, clock) = Clock::set_at(Timestamp::UNIX_EPOCH);
        let config = Config {
            browser_command: command(&["sh", "-c", "exec sleep 30"]),
            ..Config::default()
        };
        let served = Served::configured(clock, config).await;
        let coordinator = served.coordinator.clone();
        let opened = tokio::spawn(async move { coordinator.open_board().await });
        while !opened.is_finished() {
            time.pass(Duration::from_secs(1));
            tokio::task::yield_now().await;
        }
        opened.await.unwrap().unwrap();
    }

    #[test]
    fn a_browser_leaves_out_the_port_every_page_has() {
        for (port, expected) in [(80, "http://127.0.0.1"), (24_700, "http://127.0.0.1:24700")] {
            assert_eq!(origin(([127, 0, 0, 1], port).into()), expected);
        }
    }
}
