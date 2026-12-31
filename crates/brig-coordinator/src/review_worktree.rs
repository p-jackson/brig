use std::collections::{BTreeSet, HashMap, HashSet};
use std::ffi::{OsStr, OsString};
use std::fmt;
use std::fs::{self, Permissions};
use std::io;
use std::iter;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process;
use std::time::Duration;

use brig_domain::{CommitId, TaskId};
use jiff::Timestamp;
use tokio::task::spawn_blocking;

use crate::Clock;
use crate::checkout::{entries, path_of};
use crate::commands::{Settings, is_on_the_path};
use crate::git::{GitError, answer, finish, safe_git, within};

const LONGEST_CHECK_OUT: Duration = Duration::from_mins(5);
const LONGEST_LOOK: Duration = Duration::from_secs(20);
const LONGEST_ANSWER: usize = 1024 * 1024;
const LONGEST_LISTING: usize = 256 * 1024 * 1024;
const LONGEST_LIST_OF_NAMES: usize = 64 * 1024 * 1024;
const MOST_BYTES: u64 = 10 * 1024 * 1024 * 1024;
const CHECKING: &str = ".checking-";
const DELETED: &str = ".deleted-";
const MOST_MOVES: usize = 10_000;
const COMPARED: &str = "brig-index";
const LOCKS: [&str; 3] = ["index.lock", "HEAD.lock", "logs/HEAD.lock"];
const SUBMODULE: &[u8] = b"160000 ";
const LOCKED_BY_GIT_ITSELF: &str = "initializing";
const NO_ATTRIBUTES: &str = "4b825dc642cb6eb9a060e54bf8d69288fbee4904";
const SETTINGS: [&str; 11] = [
    "core.attributesFile=/dev/null",
    "core.autocrlf=false",
    "core.checkStat=default",
    "core.ignoreStat=false",
    "core.protectHFS=true",
    "core.protectNTFS=true",
    "core.sparseCheckout=false",
    "core.trustctime=true",
    "core.untrackedCache=false",
    "submodule.recurse=false",
    "worktree.useRelativePaths=false",
];

/// What makes a review worktree another than Brig left.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Edit {
    /// A file was changed, added or removed. This is the first one found.
    File(PathBuf),
    /// Something is staged.
    Staged,
    /// Commits were made in it that no branch or tag holds.
    Commits,
    /// Another commit is checked out.
    OtherCommit,
    /// A branch is checked out.
    Branch(String),
    /// Git was told to keep it.
    Locked,
    /// Git does not list it as a worktree of the registered checkout.
    NotListed,
}

impl fmt::Display for Edit {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::File(file) => {
                let file = file.to_string_lossy();
                write!(formatter, "the file `{}` differs", file.escape_debug())
            }
            Self::Staged => formatter.write_str("something is staged"),
            Self::Commits => formatter.write_str("commits were made in it"),
            Self::OtherCommit => formatter.write_str("another commit is checked out"),
            Self::Branch(name) => {
                let name = name.escape_debug();
                write!(formatter, "the branch `{name}` is checked out")
            }
            Self::Locked => formatter.write_str("it is locked"),
            Self::NotListed => formatter.write_str("git does not list it"),
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum WorktreeError {
    #[error("the commit holds too much to check out")]
    TooLarge,
    #[error("git may be running: {} is there", .0.display())]
    Busy(PathBuf),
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

pub struct Left {
    pub head: CommitId,
    pub next: Option<CommitId>,
}

impl Left {
    fn commits(&self) -> impl Iterator<Item = &CommitId> {
        iter::once(&self.head).chain(&self.next)
    }

    fn named(&self, id: &str) -> Option<CommitId> {
        self.commits().find(|commit| commit.as_str() == id).cloned()
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum Look {
    AsLeft(CommitId),
    HalfMoved,
    Edited(Edit, CommitId),
}

#[derive(Default)]
struct Registered {
    head: String,
    branch: Option<String>,
    is_locked: bool,
}

impl ReviewWorktree<'_> {
    pub fn is_there(&self) -> bool {
        is_there(self.path)
    }

    pub fn checkout_is_gone(&self) -> bool {
        is_gone(self.checkout)
    }

    pub async fn make(&self, head: &CommitId) -> Result<(), WorktreeError> {
        let make = async {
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
            self.forget_earlier_moves().await?;
            self.check_out(head).await
        };
        within(self.clock, LONGEST_CHECK_OUT, change).await
    }

    pub async fn refuse_when_busy(&self, was_cut_short: bool) -> Result<(), WorktreeError> {
        let own = within(self.clock, LONGEST_LOOK, self.own_directory()).await?;
        for lock in LOCKS.map(|lock| own.join(lock)) {
            let made_at = match lock.symlink_metadata() {
                Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
                found => Timestamp::try_from(found?.modified()?).map_err(io::Error::other)?,
            };
            let age = Duration::try_from(self.clock.now().duration_since(made_at));
            if !was_cut_short || age.unwrap_or_default() <= LONGEST_CHECK_OUT {
                return Err(WorktreeError::Busy(lock));
            }
            fs::remove_file(lock)?;
        }
        Ok(())
    }

    pub async fn look(&self, left: &Left) -> Result<Look, GitError> {
        self.look_in(self.path, left).await
    }

    async fn look_in(&self, at: &Path, left: &Left) -> Result<Look, GitError> {
        within(self.clock, LONGEST_CHECK_OUT, self.compare(at, left)).await
    }

    pub async fn is_locked(&self) -> Result<bool, GitError> {
        let registered = within(self.clock, LONGEST_LOOK, self.registered()).await?;
        Ok(registered.is_some_and(|registered| registered.is_locked))
    }

    pub async fn forget_the_missing(&self, left: &Left) -> Result<Option<Edit>, GitError> {
        let look = async {
            let Some(registered) = self.registered().await? else {
                return Ok::<_, GitError>(None);
            };
            if registered.is_locked {
                return Ok(Some(Edit::Locked));
            }
            let own = self.own_directory().await?;
            if self.holds_commits(&own, &registered, left).await? {
                return Ok(Some(Edit::Commits));
            }
            let is_staged = !self.has_staged_one_of(&own, left, &registered.head).await?;
            Ok(is_staged.then_some(Edit::Staged))
        };
        let edit = within(self.clock, LONGEST_LOOK, look).await?;
        if edit.is_none() {
            self.forget().await?;
        }
        Ok(edit)
    }

    pub async fn delete_unless_edited(&self, left: &Left) -> Result<Option<Edit>, GitError> {
        if let Look::Edited(edit, _) = self.look(left).await? {
            return Ok(Some(edit));
        }
        self.set_aside()?;
        self.delete_what_is_aside(left).await
    }

    pub fn set_aside(&self) -> io::Result<()> {
        fs::rename(self.path, beside(self.path, CHECKING))
    }

    pub async fn delete_what_is_aside(&self, left: &Left) -> Result<Option<Edit>, GitError> {
        let aside = beside(self.path, CHECKING);
        let edit = match self.look_in(&aside, left).await {
            Ok(Look::AsLeft(_) | Look::HalfMoved) => {
                self.delete_from(&aside).await?;
                return Ok(None);
            }
            Ok(Look::Edited(edit, _)) => Ok(Some(edit)),
            Err(error) => Err(error),
        };
        self.put_back(&aside)?;
        edit
    }

    pub async fn delete_unfinished(&self) -> Result<bool, GitError> {
        let registered = within(self.clock, LONGEST_LOOK, self.registered()).await?;
        if registered.is_none() || !self.is_known().await? {
            return Ok(fs::remove_dir(self.path).is_ok());
        }
        self.delete().await?;
        Ok(true)
    }

    pub async fn is_known(&self) -> Result<bool, GitError> {
        if self.checkout_is_gone() {
            let link = fs::read(self.path.join(".git")).unwrap_or_default();
            let own = link.strip_prefix(b"gitdir: ").map(<[u8]>::trim_ascii_end);
            let kept_in = own.and_then(|own| path_of(own).parent());
            return Ok(kept_in == Some(&self.checkout.join(".git/worktrees")));
        }
        within(self.clock, LONGEST_LOOK, self.is_of_the_checkout(self.path)).await
    }

    pub async fn finish_what_was_cut_short(&self) -> Result<bool, GitError> {
        let deleted = beside(self.path, DELETED);
        if is_there(&deleted) {
            let finish = async {
                if !self.is_there() {
                    self.forget().await?;
                }
                Ok(delete_all(&deleted).await?)
            };
            let finished: Result<(), GitError> = finish.await;
            if finished.is_err() {
                self.put_back(&deleted)?;
            }
            finished?;
        }
        let aside = beside(self.path, CHECKING);
        Ok(!is_there(&aside) || put_back(&aside, self.path)?)
    }

    pub async fn delete(&self) -> Result<(), GitError> {
        self.delete_from(self.path).await
    }

    async fn delete_from(&self, directory: &Path) -> Result<(), GitError> {
        let deleted = beside(self.path, DELETED);
        fs::rename(directory, &deleted)?;
        let done = async {
            self.forget().await?;
            Ok(delete_all(&deleted).await?)
        };
        let done = done.await;
        if done.is_err() {
            self.put_back(&deleted)?;
        }
        done
    }

    fn put_back(&self, aside: &Path) -> Result<(), GitError> {
        if put_back(aside, self.path)? {
            return Ok(());
        }
        let (aside, path) = (aside.display(), self.path.display());
        let in_the_way = format!("{aside} could not go back, because something is at {path}");
        Err(GitError::Failed(in_the_way))
    }

    pub async fn forget(&self) -> Result<(), GitError> {
        let forget = async {
            if self.registered().await?.is_none() {
                return Ok(());
            }
            let mut git = self.git_in(self.checkout).await?;
            git.args(["worktree", "remove", "--force", "--force"])
                .arg(self.path);
            answer(git, &b""[..], LONGEST_ANSWER).await?;
            Ok(())
        };
        within(self.clock, LONGEST_LOOK, forget).await
    }

    pub async fn settings_that_may_run_its_files(&self) -> Result<Vec<String>, GitError> {
        let read = async {
            let directory = if self.is_of_the_checkout(self.path).await? {
                self.path
            } else {
                self.checkout
            };
            let mut git = safe_git(directory);
            git.args(["config", "--list", "--null", "--show-scope"]);
            answer(git, &b""[..], LONGEST_ANSWER).await
        };
        let listed = within(self.clock, LONGEST_LOOK, read).await?;
        let settings = Settings {
            is_here: &|name| self.path.join(name).is_file(),
            is_on_the_path: &is_on_the_path,
        };
        Ok(settings.that_may_run_files_of_the_worktree(&listed))
    }

    async fn registered(&self) -> Result<Option<Registered>, GitError> {
        if self.checkout_is_gone() {
            return Ok(None);
        }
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
                ("branch", name) => {
                    let name = name.strip_prefix("refs/heads/").unwrap_or(name);
                    registered.branch = Some(name.into());
                }
                ("locked", reason) => registered.is_locked = reason != LOCKED_BY_GIT_ITSELF,
                _ => {}
            }
        }
        Ok(Some(registered))
    }

    async fn own_directory(&self) -> Result<PathBuf, GitError> {
        let mut git = safe_git(self.checkout);
        git.args(["rev-parse", "--path-format=absolute", "--git-common-dir"]);
        let common = answer(git, &b""[..], LONGEST_ANSWER).await?;
        let common = common.strip_suffix(b"\n").unwrap_or(&common);
        for entry in fs::read_dir(path_of(common).join("worktrees"))? {
            let own = entry?.path();
            let Ok(link) = fs::read(own.join("gitdir")) else {
                continue;
            };
            let link = own.join(path_of(link.trim_ascii_end()));
            let is_it = link.parent().is_some_and(|worktree| {
                let inside = worktree.parent().map(fs::canonicalize);
                let inside = inside.and_then(Result::ok);
                inside
                    .zip(worktree.file_name())
                    .is_some_and(|(inside, name)| inside.join(name) == self.path)
            });
            if is_it {
                return Ok(own);
            }
        }
        let path = self.path.display();
        let missing = format!("git holds no directory for the worktree {path}");
        Err(GitError::Failed(missing))
    }

    async fn git_of(&self, own: &Path) -> Result<process::Command, GitError> {
        let mut git = self.git_in(self.checkout).await?;
        git.arg("--git-dir").arg(own);
        Ok(git)
    }

    async fn holds_commits(
        &self,
        own: &Path,
        registered: &Registered,
        left: &Left,
    ) -> Result<bool, GitError> {
        let mut git = self.git_of(own).await?;
        git.args(["log", "--walk-reflogs", "--no-show-signature"])
            .args(["--format=%H", "HEAD", "--"]);
        let moves = answer(git, &b""[..], LONGEST_LISTING).await?;
        let moves = String::from_utf8_lossy(&moves);
        let stood_at: BTreeSet<&str> = moves
            .lines()
            .chain([&*registered.head])
            .filter(|id| left.named(id).is_none())
            .collect();
        if stood_at.is_empty() || stood_at.len() > MOST_MOVES {
            return Ok(!stood_at.is_empty());
        }
        let mut git = self.git_of(own).await?;
        git.args(["rev-list", "--max-count=1"])
            .args(stood_at)
            .arg("--not")
            .args(left.commits().map(CommitId::as_str))
            .args(["--branches", "--tags", "--remotes"]);
        Ok(!answer(git, &b""[..], LONGEST_ANSWER).await?.is_empty())
    }

    async fn forget_earlier_moves(&self) -> Result<(), GitError> {
        let own = self.own_directory().await?;
        let mut git = self.git_of(&own).await?;
        git.args(["reflog", "exists", "HEAD"]);
        let exists = finish(git, &b""[..], LONGEST_ANSWER).await?;
        if exists.found_nothing() {
            return Ok(());
        }
        exists.answer()?;
        let mut git = self.git_of(&own).await?;
        git.args(["reflog", "expire", "--expire=all"])
            .args(["--expire-unreachable=all", "HEAD"]);
        answer(git, &b""[..], LONGEST_ANSWER).await?;
        Ok(())
    }

    async fn has_staged_one_of(
        &self,
        own: &Path,
        left: &Left,
        head: &str,
    ) -> Result<bool, GitError> {
        for commit in left.commits().map(CommitId::as_str).chain([head]) {
            let mut git = self.git_of(own).await?;
            git.args(["diff-index", "--cached", "--quiet", commit, "--"]);
            let compared = finish(git, &b""[..], LONGEST_ANSWER).await?;
            if !compared.found_nothing() {
                compared.answer()?;
                return Ok(true);
            }
        }
        Ok(false)
    }

    async fn compare(&self, at: &Path, left: &Left) -> Result<Look, GitError> {
        let edited = |edit, head| Ok(Look::Edited(edit, head));
        let Some(registered) = self.registered().await? else {
            return edited(Edit::NotListed, left.head.clone());
        };
        let stands_at = left.named(&registered.head);
        let head = stands_at.clone().unwrap_or_else(|| left.head.clone());
        if !self.is_of_the_checkout(at).await? {
            return edited(Edit::NotListed, head);
        }
        if registered.is_locked {
            return edited(Edit::Locked, head);
        }
        if let Some(branch) = registered.branch {
            return edited(Edit::Branch(branch), head);
        }
        let own = self.own_directory().await?;
        if self.holds_commits(&own, &registered, left).await? {
            return edited(Edit::Commits, head);
        }
        if stands_at.is_none() {
            return edited(Edit::OtherCommit, head);
        }
        let Some(edit) = self.edit_in(at).await? else {
            return Ok(Look::AsLeft(head));
        };
        let Some(next) = &left.next else {
            return edited(edit, head);
        };
        if !self.has_staged_one_of(&own, left, &registered.head).await? {
            return edited(Edit::Staged, head);
        }
        match self.edit_besides_a_move(at, &own, &left.head, next).await? {
            Some(edit) => edited(edit, head),
            None => Ok(Look::HalfMoved),
        }
    }

    async fn edit_besides_a_move(
        &self,
        at: &Path,
        own: &Path,
        from: &CommitId,
        to: &CommitId,
    ) -> Result<Option<Edit>, GitError> {
        let before = self.compared_with(at, own, from).await?;
        let after = self.compared_with(at, own, to).await?;
        let top = at.to_owned();
        let files = spawn_blocking(move || files_in(&top)).await;
        let files = files.map_err(io::Error::other)??;
        for file in &files {
            let name = file.as_os_str().as_bytes();
            if before.holds(name) || after.holds(name) {
                continue;
            }
            let is_partly_written = match after.tracked.get(name) {
                Some(entry) => self.is_start_of(&at.join(file), entry).await?,
                None => false,
            };
            if !is_partly_written {
                return Ok(Some(Edit::File(file.clone())));
            }
        }
        let missing = before.tracked.iter().find(|&(name, entry)| {
            !entry.starts_with(SUBMODULE)
                && after.tracked.get(name) == Some(entry)
                && !files.contains(Path::new(OsStr::from_bytes(name)))
        });
        Ok(missing.map(|(name, _)| Edit::File(OsStr::from_bytes(name).into())))
    }

    async fn compared_with(
        &self,
        at: &Path,
        own: &Path,
        commit: &CommitId,
    ) -> Result<Compared, GitError> {
        let mut git = safe_git(self.checkout);
        git.args(["ls-tree", "-r", "-z", commit.as_str()]);
        let listed = answer(git, &b""[..], LONGEST_LISTING).await?;
        let tracked = entries(&listed).filter_map(|entry| {
            let end = entry.iter().position(|&byte| byte == b'\t')?;
            Some((entry.get(end + 1..)?.to_vec(), entry.get(..end)?.to_vec()))
        });
        let index = own.join(COMPARED);
        for left_over in [&index, &index.with_extension("lock")] {
            match fs::remove_file(left_over) {
                Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                removed => removed?,
            }
        }
        let differing = async {
            let mut git = self.git_in(at).await?;
            git.env("GIT_INDEX_FILE", &index)
                .args(["read-tree", commit.as_str()]);
            answer(git, &b""[..], LONGEST_ANSWER).await?;
            let mut git = self.git_in(at).await?;
            git.env("GIT_INDEX_FILE", &index)
                .args(["diff", "--name-only", "-z", "--no-renames"])
                .args(["--no-ext-diff", "--no-textconv"])
                .arg("--ignore-submodules=dirty");
            answer(git, &b""[..], LONGEST_LISTING).await
        };
        let differing = differing.await?;
        fs::remove_file(&index)?;
        Ok(Compared {
            tracked: tracked.collect(),
            differing: entries(&differing).map(<[u8]>::to_vec).collect(),
        })
    }

    async fn is_start_of(&self, file: &Path, entry: &[u8]) -> Result<bool, GitError> {
        let about = file.symlink_metadata()?;
        let most = u64::try_from(LONGEST_LISTING).unwrap_or(u64::MAX);
        let id = entry.rsplit(|&byte| byte == b' ').next();
        let Some(id) = id.filter(|_| about.is_file() && about.len() <= most) else {
            return Ok(false);
        };
        let mut git = safe_git(self.checkout);
        git.args(["cat-file", "blob"]).arg(OsStr::from_bytes(id));
        match answer(git, &b""[..], LONGEST_LISTING).await {
            Err(GitError::TooLong) => Ok(false),
            whole => Ok(whole?.starts_with(&fs::read(file)?)),
        }
    }

    async fn is_of_the_checkout(&self, at: &Path) -> Result<bool, GitError> {
        let common = ["rev-parse", "--path-format=absolute", "--git-common-dir"];
        let mut git = safe_git(self.checkout);
        git.args(common);
        let of_checkout = answer(git, &b""[..], LONGEST_ANSWER).await?;
        let mut git = safe_git(at);
        git.args(common).arg("--show-toplevel");
        let here = finish(git, &b""[..], LONGEST_ANSWER).await?;
        let expected = [&of_checkout, at.as_os_str().as_bytes(), b"\n"].concat();
        Ok(here.answer().is_ok_and(|here| here == expected))
    }

    async fn edit_in(&self, at: &Path) -> Result<Option<Edit>, GitError> {
        let mut git = self.git_in(at).await?;
        git.args(["status", "--porcelain=v1", "-z", "--no-renames"])
            .args(["--untracked-files=no", "--ignore-submodules=dirty"]);
        let changed = answer(git, &b""[..], LONGEST_LISTING).await?;
        if let Some(file) = entries(&changed).next().and_then(|entry| entry.get(3..)) {
            return Ok(Some(Edit::File(OsStr::from_bytes(file).into())));
        }
        let mut git = self.git_in(at).await?;
        git.args(["ls-files", "-v", "-z"]);
        let listed = answer(git, &b""[..], LONGEST_LISTING).await?;
        let top = at.to_owned();
        let look = move || {
            let mut tracked = HashSet::new();
            for entry in entries(&listed) {
                let Some(file) = entry.strip_prefix(b"H ") else {
                    let file = entry.get(2..).unwrap_or_default();
                    return Ok(Some(OsStr::from_bytes(file).into()));
                };
                tracked.insert(file);
            }
            first_file(&top, |file| !tracked.contains(file.as_os_str().as_bytes()))
        };
        let file = spawn_blocking(look).await.map_err(io::Error::other)??;
        Ok(file.map(Edit::File))
    }

    pub async fn refuse_what_is_too_large(&self, head: &CommitId) -> Result<(), WorktreeError> {
        within(self.clock, LONGEST_CHECK_OUT, self.measure(head)).await
    }

    async fn measure(&self, head: &CommitId) -> Result<(), WorktreeError> {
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
        if !self.is_of_the_checkout(self.path).await? {
            let path = self.path.display();
            return Err(GitError::Failed(format!("{path} is no worktree of the checkout")).into());
        }
        let mut git = self.git_in(self.path).await?;
        git.args(["checkout", "--quiet", "--detach", "--no-overwrite-ignore"])
            .args([head.as_str(), "--"]);
        answer(git, &b""[..], LONGEST_ANSWER).await?;
        let mut git = self.git_in(self.path).await?;
        git.args(["read-tree", head.as_str()]);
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

struct Compared {
    tracked: HashMap<Vec<u8>, Vec<u8>>,
    differing: HashSet<Vec<u8>>,
}

impl Compared {
    fn holds(&self, file: &[u8]) -> bool {
        self.tracked.contains_key(file) && !self.differing.contains(file)
    }
}

fn files_in(top: &Path) -> io::Result<BTreeSet<PathBuf>> {
    let mut files = BTreeSet::new();
    first_file(top, |file| {
        files.insert(file.to_owned());
        false
    })?;
    Ok(files)
}

fn first_file(top: &Path, mut is_wanted: impl FnMut(&Path) -> bool) -> io::Result<Option<PathBuf>> {
    let mut waiting = vec![PathBuf::new()];
    while let Some(inside) = waiting.pop() {
        for entry in fs::read_dir(top.join(&inside))? {
            let entry = entry?;
            let file = inside.join(entry.file_name());
            if entry.file_type()?.is_dir() {
                waiting.push(file);
            } else if file != Path::new(".git") && is_wanted(&file) {
                return Ok(Some(file));
            }
        }
    }
    Ok(None)
}

pub fn is_gone(checkout: &Path) -> bool {
    !is_there(&checkout.join(".git"))
}

fn is_there(path: &Path) -> bool {
    !matches!(path.symlink_metadata(), Err(error) if error.kind() == io::ErrorKind::NotFound)
}

fn beside(worktree: &Path, state: &str) -> PathBuf {
    let mut name = OsString::from(state);
    name.push(worktree.file_name().unwrap_or_default());
    worktree.with_file_name(name)
}

pub fn unfinished(review_directory: &Path) -> io::Result<BTreeSet<TaskId>> {
    let held = match fs::read_dir(review_directory) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(BTreeSet::new()),
        held => held?,
    };
    let mut tasks = BTreeSet::new();
    for entry in held {
        let name = entry?.file_name();
        let name = name.to_string_lossy();
        let task = [CHECKING, DELETED]
            .iter()
            .find_map(|state| name.strip_prefix(state));
        tasks.extend(task.and_then(|task| task.parse().ok()).map(TaskId));
    }
    Ok(tasks)
}

fn put_back(aside: &Path, worktree: &Path) -> io::Result<bool> {
    match fs::rename(aside, worktree) {
        Err(error)
            if matches!(
                error.kind(),
                io::ErrorKind::DirectoryNotEmpty
                    | io::ErrorKind::AlreadyExists
                    | io::ErrorKind::NotADirectory
            ) =>
        {
            Ok(false)
        }
        back => back.map(|()| true),
    }
}

async fn delete_all(directory: &Path) -> io::Result<()> {
    let directory = directory.to_owned();
    let delete = move || match fs::remove_dir_all(&directory) {
        Err(error) if error.kind() == io::ErrorKind::PermissionDenied => {
            make_writable(&directory)?;
            fs::remove_dir_all(&directory)
        }
        deleted => deleted,
    };
    spawn_blocking(delete).await.map_err(io::Error::other)?
}

fn make_writable(directory: &Path) -> io::Result<()> {
    let mut waiting = vec![directory.to_owned()];
    while let Some(inside) = waiting.pop() {
        let mode = inside.symlink_metadata()?.permissions().mode();
        fs::set_permissions(&inside, Permissions::from_mode(mode | 0o700))?;
        for entry in fs::read_dir(inside)? {
            let entry = entry?;
            if entry.file_type()?.is_dir() {
                waiting.push(entry.path());
            }
        }
    }
    Ok(())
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
