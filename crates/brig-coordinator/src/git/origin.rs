use std::fs::{File, TryLockError};
use std::path::Path;
use std::process;
use std::time::Duration;

use brig_domain::{CommitId, with_hidden_shown};

use super::{
    Done, FETCH, GitError, LONGEST_ANSWER, LONGEST_FETCH, MOST_CHARACTERS_LOGGED, OnOrigin,
    RegisteredCheckout, answer, finish,
};
use crate::Clock;

const BETWEEN_TRIES: Duration = Duration::from_millis(100);
const WITHOUT_ASKING: [(&str, &str); 4] = [
    ("GCM_INTERACTIVE", "never"),
    ("GIT_ASKPASS", ""),
    ("SSH_ASKPASS", "false"),
    ("SSH_ASKPASS_REQUIRE", "force"),
];
/// The hidden ref of a registered checkout that [`fetch_origin_for`] moves to the newest commit of
/// the default branch of `origin`.
pub const OF_ORIGIN: &str = "refs/brig/origin/default";
const NEWEST: &str = "refs/brig/origin/newest";
const NOT_A_REASON: &str = "warning: ignoring ";
const SETTINGS: [&str; 4] = [
    "-c",
    "credential.interactive=false",
    "-c",
    "remote.origin.followRemoteHEAD=never",
];

/// Why the default branch of `origin` was not fetched.
#[derive(Debug, thiserror::Error)]
#[error(transparent)]
pub struct FetchOriginError(GitError);

/// Fetches the default branch of `origin` into a hidden ref of a registered checkout, where the
/// Coordinator looks for a base it could not find. It asks nobody when the checkout knows by now
/// that the base is on that branch.
///
/// It runs git with the credentials of the process that calls it, so the Coordinator never does.
pub async fn fetch_origin_for(checkout: &Path, base: &CommitId) -> Result<(), FetchOriginError> {
    let clock = Clock::system();
    let checkout = RegisteredCheckout::at(&clock, checkout);
    checkout.fetch_origin(base).await.map_err(FetchOriginError)
}

impl RegisteredCheckout<'_> {
    pub async fn fetch_origin(&self, base: &CommitId) -> Result<(), GitError> {
        let _alone = match self.within(LONGEST_FETCH, self.fetches_alone()).await {
            Err(GitError::TimedOut(_)) => return Ok(()),
            lock => lock?,
        };
        if self.look_for(base, &[]).await == OnOrigin::Yes {
            return Ok(());
        }
        self.within(LONGEST_FETCH, self.fetch_its_default_branch())
            .await
    }

    async fn fetches_alone(&self) -> Result<File, GitError> {
        let objects = File::open(self.objects().await?)?;
        loop {
            match objects.try_lock() {
                Ok(()) => return Ok(objects),
                Err(TryLockError::WouldBlock) => self.clock.sleep(BETWEEN_TRIES).await,
                Err(TryLockError::Error(error)) => return Err(error.into()),
            }
        }
    }

    async fn fetch_its_default_branch(&self) -> Result<(), GitError> {
        let quarantine = self.quarantine().await?;
        let mut git = without_asking(quarantine.git());
        git.args(FETCH)
            .args(["--no-quiet", "--no-progress", "--dry-run", "--porcelain"]);
        for known in ["heads", "remotes", "tags", "brig/origin"] {
            git.arg(format!("--negotiation-tip=refs/{known}/*"));
        }
        git.args(["origin", &format!("+HEAD:{NEWEST}")]);
        let fetched = finish(git, &b""[..], LONGEST_ANSWER).await?;
        if !fetched.status.success() {
            return Err(GitError::Failed(reason_in(&fetched)));
        }
        let fetched = String::from_utf8_lossy(&fetched.stdout);
        let newest = fetched.lines().find_map(|line| {
            let (_, id) = line.strip_suffix(NEWEST)?.trim_end().rsplit_once(' ')?;
            id.parse::<CommitId>().ok()
        });
        let newest =
            newest.ok_or_else(|| GitError::Failed("git named no commit of `origin`".into()))?;
        quarantine.let_out()?;
        let mut git = self.git();
        git.args(["update-ref", "--no-deref", OF_ORIGIN, newest.as_str()]);
        answer(git, &b""[..], LONGEST_ANSWER).await?;
        Ok(())
    }
}

fn without_asking(mut git: process::Command) -> process::Command {
    git.args(SETTINGS).envs(WITHOUT_ASKING);
    git
}

fn reason_in(failed: &Done) -> String {
    let said = String::from_utf8_lossy(&failed.stderr);
    let lines = said.lines().map(str::trim);
    let lines = lines.filter(|line| !line.is_empty() && !line.starts_with(NOT_A_REASON));
    let said: Vec<_> = lines.collect();
    let said = said.join(" ").replace(char::is_control, " ");
    let said = with_hidden_shown(&said);
    let said: String = said.chars().take(MOST_CHARACTERS_LOGGED).collect();
    if said.is_empty() {
        format!("git said nothing and ended with {}", failed.status)
    } else {
        said
    }
}
