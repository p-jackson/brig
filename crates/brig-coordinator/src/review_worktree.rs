use std::collections::{BTreeSet, HashSet};
use std::ffi::{OsStr, OsString};
use std::fs;
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::process;
use std::time::Duration;

use brig_domain::CommitId;
use tokio::task::spawn_blocking;

use crate::Clock;
use crate::checkout::{entries, path_of};
use crate::git::{GitError, answer, finish, safe_git, within};

const LONGEST_CHECK_OUT: Duration = Duration::from_mins(5);
const LONGEST_LOOK: Duration = Duration::from_secs(20);
const LONGEST_ANSWER: usize = 1024 * 1024;
const LONGEST_LISTING: usize = 256 * 1024 * 1024;
const LONGEST_LIST_OF_NAMES: usize = 64 * 1024 * 1024;
const MOST_BYTES: u64 = 10 * 1024 * 1024 * 1024;
const DELETED: &str = ".deleted-";
const NO_ATTRIBUTES: &str = "4b825dc642cb6eb9a060e54bf8d69288fbee4904";
const SETTINGS: [&str; 9] = [
    "core.attributesFile=/dev/null",
    "core.autocrlf=false",
    "core.ignoreStat=false",
    "core.protectHFS=true",
    "core.protectNTFS=true",
    "core.sparseCheckout=false",
    "core.untrackedCache=false",
    "submodule.recurse=false",
    "worktree.useRelativePaths=false",
];

#[derive(Debug, thiserror::Error)]
pub enum WorktreeError {
    #[error("the commit holds too much to check out")]
    TooLarge,
    #[error(transparent)]
    Git(#[from] GitError),
}

impl From<io::Error> for WorktreeError {
    fn from(error: io::Error) -> Self {
        Self::Git(error.into())
    }
}

pub struct ReviewWorktree<'a> {
    pub clock: &'a Clock,
    pub checkout: &'a Path,
    pub path: &'a Path,
}

#[derive(Default)]
struct Registered {
    head: String,
    is_detached: bool,
    is_locked: bool,
}

impl Registered {
    fn is_at_one_of(&self, commits: &[CommitId]) -> bool {
        self.is_detached && commits.iter().any(|commit| commit.as_str() == self.head)
    }
}

impl ReviewWorktree<'_> {
    pub fn is_there(&self) -> bool {
        self.path.symlink_metadata().is_ok()
    }

    pub async fn make(&self, head: &CommitId) -> Result<(), WorktreeError> {
        let make = async {
            self.refuse_what_is_too_large(head).await?;
            let mut git = self.git_in(self.checkout).await?;
            git.args(["worktree", "add", "--quiet", "--detach", "--no-checkout"])
                .arg(self.path)
                .arg(head.as_str());
            answer(git, &b""[..], LONGEST_ANSWER).await?;
            self.check_out(head).await
        };
        within(self.clock, LONGEST_CHECK_OUT, make).await
    }

    pub async fn move_to(&self, head: &CommitId) -> Result<(), WorktreeError> {
        let change = async {
            self.refuse_what_is_too_large(head).await?;
            self.check_out(head).await
        };
        within(self.clock, LONGEST_CHECK_OUT, change).await
    }

    pub async fn is_edited(&self, since: &[CommitId]) -> Result<bool, GitError> {
        within(self.clock, LONGEST_LOOK, self.differs_from(since)).await
    }

    pub async fn is_locked(&self) -> Result<bool, GitError> {
        let registered = within(self.clock, LONGEST_LOOK, self.registered()).await?;
        Ok(registered.is_some_and(|registered| registered.is_locked))
    }

    pub async fn forget_unless_moved_on(&self, since: &[CommitId]) -> Result<(), GitError> {
        let registered = within(self.clock, LONGEST_LOOK, self.registered()).await?;
        match registered {
            None => Ok(()),
            Some(registered) if registered.is_at_one_of(since) => self.forget().await,
            Some(_) => Err(GitError::Failed(
                "its directory is gone and commits were made in it".into(),
            )),
        }
    }

    pub async fn delete(&self) -> io::Result<()> {
        let mut bits = [0; 8];
        getrandom::fill(&mut bits)?;
        let name = format!("{DELETED}{:016x}", u64::from_ne_bytes(bits));
        let aside = self.path.with_file_name(name);
        fs::rename(self.path, &aside)?;
        let path = self.path.display();
        if let Err(error) = self.forget().await {
            tracing::warn!(%path, %error, "git still lists a review worktree that is deleted");
        }
        if let Err(error) = delete_all(aside).await {
            tracing::warn!(%path, %error, "could not delete all of a review worktree");
        }
        Ok(())
    }

    async fn forget(&self) -> Result<(), GitError> {
        let forget = async {
            if self.registered().await?.is_none() {
                return Ok(());
            }
            let mut git = self.git_in(self.checkout).await?;
            git.args(["worktree", "remove", "--force"]).arg(self.path);
            answer(git, &b""[..], LONGEST_ANSWER).await?;
            Ok(())
        };
        within(self.clock, LONGEST_LOOK, forget).await
    }

    async fn registered(&self) -> Result<Option<Registered>, GitError> {
        let mut git = safe_git(self.checkout);
        git.args(["worktree", "list", "--porcelain"]);
        let listed = answer(git, &b""[..], LONGEST_ANSWER).await?;
        let mut lines = listed.split(|&byte| byte == b'\n');
        let is_it = |line: &[u8]| {
            let path = line.strip_prefix(b"worktree ");
            path.is_some_and(|path| path_of(path) == self.path)
        };
        if !lines.any(is_it) {
            return Ok(None);
        }
        let mut registered = Registered::default();
        for line in lines.take_while(|line| !line.is_empty()) {
            let line = String::from_utf8_lossy(line);
            match line.split_once(' ').unwrap_or((&line, "")) {
                ("HEAD", head) => registered.head = head.into(),
                ("detached", _) => registered.is_detached = true,
                ("locked", _) => registered.is_locked = true,
                _ => {}
            }
        }
        Ok(Some(registered))
    }

    async fn is_of_the_checkout(&self) -> Result<bool, GitError> {
        let common = ["rev-parse", "--path-format=absolute", "--git-common-dir"];
        let mut git = safe_git(self.checkout);
        git.args(common);
        let of_checkout = answer(git, &b""[..], LONGEST_ANSWER).await?;
        let mut git = safe_git(self.path);
        git.args(common).arg("--show-toplevel");
        let here = finish(git, &b""[..], LONGEST_ANSWER).await?;
        let expected = [&of_checkout, self.path.as_os_str().as_bytes(), b"\n"].concat();
        Ok(here.answer().is_ok_and(|here| here == expected))
    }

    async fn differs_from(&self, since: &[CommitId]) -> Result<bool, GitError> {
        let Some(registered) = self.registered().await? else {
            return Ok(true);
        };
        if registered.is_locked
            || !registered.is_at_one_of(since)
            || !self.is_of_the_checkout().await?
        {
            return Ok(true);
        }
        let mut git = self.git_in(self.path).await?;
        git.args(["status", "--porcelain=v1", "-z", "--no-renames"])
            .args(["--untracked-files=no", "--ignore-submodules=dirty"]);
        let is_changed = match answer(git, &b""[..], LONGEST_ANSWER).await {
            Err(GitError::TooLong) => true,
            changed => !changed?.is_empty(),
        };
        if is_changed {
            return Ok(true);
        }
        let mut git = self.git_in(self.path).await?;
        git.args(["ls-files", "-v", "-z"]);
        let listed = answer(git, &b""[..], LONGEST_LISTING).await?;
        let top = self.path.to_owned();
        let look = move || {
            let mut tracked = HashSet::new();
            for entry in entries(&listed) {
                let Some(file) = entry.strip_prefix(b"H ") else {
                    return Ok(true);
                };
                tracked.insert(file);
            }
            holds_another_file(&top, &tracked)
        };
        Ok(spawn_blocking(look).await.map_err(io::Error::other)??)
    }

    async fn refuse_what_is_too_large(&self, head: &CommitId) -> Result<(), WorktreeError> {
        let list = async |with: &str, most| {
            let mut git = safe_git(self.checkout);
            git.args(["ls-tree", "-r", "-z", with, head.as_str()]);
            match answer(git, &b""[..], most).await {
                Err(GitError::TooLong) => Err(WorktreeError::TooLarge),
                listed => Ok(listed?),
            }
        };
        list("--name-only", LONGEST_LIST_OF_NAMES).await?;
        let listed = list("--long", LONGEST_LISTING).await?;
        let sizes = entries(&listed).filter_map(size_of);
        if sizes.fold(0, u64::saturating_add) > MOST_BYTES {
            return Err(WorktreeError::TooLarge);
        }
        Ok(())
    }

    async fn check_out(&self, head: &CommitId) -> Result<(), WorktreeError> {
        if !self.is_of_the_checkout().await? {
            let path = self.path.display();
            return Err(GitError::Failed(format!("{path} is no worktree of the checkout")).into());
        }
        let mut git = self.git_in(self.path).await?;
        git.args(["checkout", "--quiet", "--detach", "--no-overwrite-ignore"])
            .args([head.as_str(), "--"]);
        answer(git, &b""[..], LONGEST_ANSWER).await?;
        Ok(())
    }

    async fn git_in(&self, directory: &Path) -> Result<process::Command, GitError> {
        let mut settings = programs_off(directory).await?;
        settings.extend(SETTINGS.iter().filter_map(|setting| {
            let (name, value) = setting.split_once('=')?;
            Some((name.into(), value))
        }));
        let mut git = safe_git(directory);
        git.env("GIT_ATTR_NOSYSTEM", "1")
            .env("GIT_ATTR_SOURCE", NO_ATTRIBUTES)
            .env("GIT_CONFIG_COUNT", settings.len().to_string());
        for (index, (name, value)) in settings.into_iter().enumerate() {
            git.env(format!("GIT_CONFIG_KEY_{index}"), name)
                .env(format!("GIT_CONFIG_VALUE_{index}"), value);
        }
        Ok(git)
    }
}

async fn programs_off(directory: &Path) -> Result<Vec<(OsString, &'static str)>, GitError> {
    let mut git = safe_git(directory);
    git.args(["config", "--null", "--name-only", "--get-regexp"])
        .arg(r"^(filter|hook)\..*\.");
    let configured = finish(git, &b""[..], LONGEST_ANSWER).await?;
    let configured = if configured.found_nothing() {
        Vec::new()
    } else {
        configured.answer()?
    };
    let programs: BTreeSet<&[u8]> = entries(&configured)
        .filter_map(|name| {
            let end = name.iter().rposition(|&byte| byte == b'.')?;
            name.get(..end)
        })
        .collect();
    let mut off = Vec::new();
    for program in programs {
        let settings: &[_] = if program.starts_with(b"hook.") {
            &[(".enabled", "false")]
        } else {
            &[
                (".clean", ""),
                (".smudge", ""),
                (".process", ""),
                (".required", "false"),
            ]
        };
        for &(name, value) in settings {
            let mut full = OsStr::from_bytes(program).to_owned();
            full.push(name);
            off.push((full, value));
        }
    }
    Ok(off)
}

fn size_of(entry: &[u8]) -> Option<u64> {
    let about = entry.split(|&byte| byte == b'\t').next()?;
    let size = about.rsplit(|&byte| byte == b' ').next()?;
    str::from_utf8(size).ok()?.parse().ok()
}

fn holds_another_file(top: &Path, tracked: &HashSet<&[u8]>) -> io::Result<bool> {
    let mut waiting = vec![PathBuf::new()];
    while let Some(inside) = waiting.pop() {
        for entry in fs::read_dir(top.join(&inside))? {
            let entry = entry?;
            let file = inside.join(entry.file_name());
            if entry.file_type()?.is_dir() {
                waiting.push(file);
            } else if file != Path::new(".git") && !tracked.contains(file.as_os_str().as_bytes()) {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

pub async fn delete_unfinished(review_directory: &Path) -> io::Result<()> {
    let held = match fs::read_dir(review_directory) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        held => held?,
    };
    for entry in held {
        let entry = entry?;
        if entry.file_name().as_bytes().starts_with(DELETED.as_bytes()) {
            delete_all(entry.path()).await?;
        }
    }
    Ok(())
}

async fn delete_all(directory: PathBuf) -> io::Result<()> {
    let deleted = spawn_blocking(move || fs::remove_dir_all(directory)).await;
    deleted.map_err(io::Error::other)?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_size_of_a_listed_file_is_read_whatever_its_name_is() {
        let id = "0".repeat(40);
        for (entry, size) in [
            (format!("100644 blob {id}    1234\ta 99"), Some(1_234)),
            (format!("100644 blob {id} 12345678\ta\t7"), Some(12_345_678)),
            (format!("160000 commit {id}       -\t5"), None),
        ] {
            assert_eq!(size_of(entry.as_bytes()), size, "{entry}");
        }
    }
}
