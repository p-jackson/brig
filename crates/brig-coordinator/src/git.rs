use std::collections::BTreeSet;
use std::fs::{self, File, TryLockError};
use std::io;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{self, ExitStatus, Stdio};
use std::sync::{Mutex, PoisonError};
use std::thread;
use std::time::Duration;

use brig_domain::{CommitId, TaskId, sandbox_name};
use rustix::process::{Pid, Signal, WaitId, WaitIdOptions, kill_process_group, waitid};
use sha2::{Digest, Sha256};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWriteExt};
use tokio::process::{Child, ChildStdin, ChildStdout, Command};

use crate::checkout::{git_in, path_of};
use crate::implementing::EarlierBuild;
use crate::packs::{
    FetchedPack, ObjectStore, PackName, files_in, ids_in_file, modified_at, put_back_what_is_aside,
    renew,
};
use crate::review_worktree::is_gone;
use crate::{ChangeSize, Clock};

mod origin;

pub use origin::{FetchOriginError, OF_ORIGIN, fetch_origin_for};

pub const LONGEST_FETCH: Duration = Duration::from_secs(60);
const LONGEST_READ: Duration = Duration::from_secs(20);
const LONGEST_SMALL_STEP: Duration = Duration::from_secs(3);
const LONGEST_LISTING: usize = 8 * 1024 * 1024;
const LONGEST_ANSWER: usize = 64 * 1024;
const MOST_CHARACTERS_LOGGED: usize = 1_000;
const MOST_LISTED_REFS: usize = 1024 * 1024;
pub const MOST_FETCHED_FOR_A_CLAIM: u64 = 1024 * 1024 * 1024;
const BLOCK: u64 = 512;
const WITH_FILES_OF_AT_MOST: &str = r#"ulimit -c 0; ulimit -f "$0"; exec "$@""#;
const BETWEEN_LOOKS: Duration = Duration::from_millis(2);
const LOOKS_BEFORE_IT_IS_KILLED: usize = 500;
pub const OF_A_REPORT: &str = "report";
const HEAD_OF_ORIGIN: &str = "refs/remotes/origin/HEAD";
const BRANCHES_OF_ORIGIN: &str = "refs/remotes/origin/";
pub const QUARANTINE: &str = "tmp_objdir-brig-";
pub const LOCK: &str = "brig.lock";
const SETTINGS: [&str; 11] = [
    "core.alternateRefsPrefixes=refs/heads refs/remotes refs/tags",
    "core.hooksPath=/dev/null",
    "core.logAllRefUpdates=false",
    "core.bigFileThreshold=16m",
    "diff.suppressBlankEmpty=false",
    "fetch.fsckObjects=true",
    "fetch.unpackLimit=1",
    "fetch.writeCommitGraph=false",
    "gc.auto=0",
    "protocol.version=2",
    "transfer.bundleURI=false",
];
const DIFF: [&str; 6] = [
    "diff-tree",
    "-r",
    "--no-renames",
    "--no-ext-diff",
    "--no-textconv",
    "--ignore-submodules=none",
];

const HARMLESS_EXTENSIONS: [(&str, &[u8]); 2] = [
    ("extensions.preciousObjects", b"false"),
    ("extensions.refStorage", b"files"),
];
const OF_A_PARTIAL_CLONE: &str =
    r"^(extensions\.partialclone|remote\..*\.(promisor|partialclonefilter))$";
const FETCH: [&str; 8] = [
    "fetch",
    "--quiet",
    "--refmap=",
    "--no-tags",
    "--no-prune",
    "--no-write-fetch-head",
    "--no-recurse-submodules",
    "--no-auto-maintenance",
];

#[derive(Debug, thiserror::Error)]
pub enum GitError {
    #[error("it took longer than {} seconds", .0.as_secs())]
    TimedOut(Duration),
    #[error("{0}")]
    Failed(String),
    #[error("it printed too much")]
    TooLong,
    #[error(transparent)]
    Io(#[from] io::Error),
}

#[derive(Debug, thiserror::Error)]
pub enum FetchError {
    #[error("the id is not that of a commit")]
    HeadNotACommit,
    #[error("the base is not an ancestor of the head")]
    BaseNotAnAncestor,
    #[error("the base holds commits of the Change {}", .0.change)]
    BaseHoldsAChange(EarlierBuild),
    #[error("the diff is too large to read")]
    TooLarge,
    #[error("the Claim has no room for what it holds")]
    TooManyBytes,
    #[error(transparent)]
    Git(#[from] GitError),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OnOrigin {
    Yes,
    No,
    NotKnown,
}

pub struct LowestChange<'a> {
    pub known_starts: &'a [CommitId],
    pub builds_of_others: &'a [EarlierBuild],
    pub own_builds: &'a [EarlierBuild],
}

pub struct Fetched<'a> {
    pub was_base_found: Option<bool>,
    pub fingerprint: String,
    pub files: Vec<u8>,
    pub size: ChangeSize,
    pub head: FetchedCommit<'a>,
}

pub struct FetchedCommit<'a> {
    pub bytes: u64,
    holds_only_what_is_new: bool,
    quarantine: Quarantine<'a>,
}

impl FetchedCommit<'_> {
    pub fn let_out(&self) -> Result<Vec<FetchedPack>, GitError> {
        let packs = self.quarantine.let_out()?;
        let may_be_deleted = self.holds_only_what_is_new;
        Ok(if may_be_deleted { packs } else { Vec::new() })
    }
}

#[derive(Default)]
pub struct Fetches(Mutex<InFlight>);

#[derive(Default)]
struct InFlight {
    workers: BTreeSet<i64>,
    begun: u64,
}

pub struct OneFetch<'a> {
    of: &'a Fetches,
    worker: i64,
}

impl Fetches {
    pub fn begin(&self, worker: i64) -> Option<OneFetch<'_>> {
        let mut in_flight = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        in_flight.workers.insert(worker).then(|| {
            in_flight.begun += 1;
            OneFetch { of: self, worker }
        })
    }

    pub fn begun(&self) -> u64 {
        let in_flight = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        in_flight.begun
    }

    pub fn if_none_since<T>(&self, begun: u64, act: impl FnOnce() -> T) -> Option<T> {
        let in_flight = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let is_quiet = in_flight.workers.is_empty() && in_flight.begun == begun;
        is_quiet.then(act)
    }
}

impl Drop for OneFetch<'_> {
    fn drop(&mut self) {
        let mut in_flight = self.of.0.lock().unwrap_or_else(PoisonError::into_inner);
        in_flight.workers.remove(&self.worker);
    }
}

pub struct RegisteredCheckout<'a> {
    clock: &'a Clock,
    path: &'a Path,
}

impl<'a> RegisteredCheckout<'a> {
    pub fn at(clock: &'a Clock, path: &'a Path) -> Self {
        Self { clock, path }
    }

    pub async fn fetch(
        &self,
        worker: &str,
        task: TaskId,
        base: &CommitId,
        head: &CommitId,
        room: u64,
        lowest: Option<&LowestChange<'_>>,
    ) -> Result<Fetched<'a>, FetchError> {
        let look = async {
            match lowest {
                Some(lowest) => Some(self.look_for(base, lowest.known_starts).await),
                None => None,
            }
        };
        let (fetched, found) = tokio::join!(self.bring_in(worker, task, head, room), look);
        let fetched = fetched?;
        let lowest = lowest.filter(|_| found == Some(OnOrigin::No));
        let read = fetched.quarantine.read(base, head, lowest);
        let (fingerprint, files, size) = tokio::select! {
            read = read => read?,
            () = self.clock.sleep(LONGEST_READ) => return Err(FetchError::TooLarge),
        };
        Ok(Fetched {
            was_base_found: found.map(|found| found == OnOrigin::Yes),
            fingerprint,
            files,
            size,
            head: fetched,
        })
    }

    pub async fn look_for(&self, base: &CommitId, known_starts: &[CommitId]) -> OnOrigin {
        if known_starts.contains(base) {
            return OnOrigin::Yes;
        }
        let look = self.within(LONGEST_SMALL_STEP, self.is_on_default_branch(base));
        match look.await {
            Ok(true) => OnOrigin::Yes,
            Ok(false) => OnOrigin::No,
            Err(error) => {
                let checkout = self.path.display();
                tracing::warn!(%checkout, %error, "could not look for a base on `origin`");
                OnOrigin::NotKnown
            }
        }
    }

    async fn is_on_default_branch(&self, commit: &CommitId) -> Result<bool, GitError> {
        if self.leads_to(OF_ORIGIN, commit).await? {
            return Ok(true);
        }
        let mut git = self.git();
        git.args(["symbolic-ref", "--quiet", HEAD_OF_ORIGIN]);
        let named = finish(git, &b""[..], LONGEST_ANSWER).await?;
        if named.found_nothing() {
            return Ok(false);
        }
        let named = named.answer()?;
        let named = String::from_utf8_lossy(&named);
        let branch = named.trim_end_matches('\n');
        if !branch.starts_with(BRANCHES_OF_ORIGIN) {
            return Ok(false);
        }
        self.leads_to(branch, commit).await
    }

    async fn leads_to(&self, name: &str, commit: &CommitId) -> Result<bool, GitError> {
        let Some(newest) = self.commit_of(name).await? else {
            return Ok(false);
        };
        let mut git = self.git();
        git.args(["cat-file", "-e", commit.as_str()]);
        let there = finish(git, &b""[..], LONGEST_ANSWER).await?;
        if there.found_nothing() {
            return Ok(false);
        }
        there.answer()?;
        let mut git = self.git();
        git.env("GIT_GRAFT_FILE", "/dev/null").args([
            "merge-base",
            "--is-ancestor",
            commit.as_str(),
            newest.as_str(),
        ]);
        finish(git, &b""[..], LONGEST_ANSWER).await?.yes_or_no()
    }

    async fn commit_of(&self, name: &str) -> Result<Option<CommitId>, GitError> {
        let mut git = self.git();
        git.args(["for-each-ref", "--format=%(refname) %(objectname)", name]);
        let listed = finish(git, &b""[..], LONGEST_ANSWER).await?;
        let refs = String::from_utf8_lossy(&listed.stdout);
        let id = refs.lines().find_map(|line| {
            let (found, id) = line.split_once(' ')?;
            (found == name).then(|| id.parse().ok())?
        });
        if id.is_some() || (listed.status.success() && listed.stderr.is_empty()) {
            Ok(id)
        } else {
            Err(listed.failure())
        }
    }

    pub async fn fetch_alone(
        &self,
        worker: &str,
        task: TaskId,
        commit: &CommitId,
        room: u64,
    ) -> Result<FetchedCommit<'a>, FetchError> {
        let fetched = self.bring_in(worker, task, commit, room).await?;
        let look = fetched.quarantine.is_a_commit(commit);
        if !self.within(LONGEST_SMALL_STEP, look).await? {
            return Err(FetchError::HeadNotACommit);
        }
        Ok(fetched)
    }

    async fn bring_in(
        &self,
        worker: &str,
        task: TaskId,
        head: &CommitId,
        room: u64,
    ) -> Result<FetchedCommit<'a>, FetchError> {
        let quarantine = self.within(LONGEST_SMALL_STEP, self.quarantine()).await?;
        let begun = self.clock.moment().passed();
        let fetch = quarantine.fetch(worker, task, head, room);
        let fetched = self.within(LONGEST_FETCH, fetch).await;
        let bytes = quarantine.bytes().map_err(GitError::from)?;
        if bytes > room || (fetched.is_err() && bytes >= room / BLOCK * BLOCK) {
            return Err(FetchError::TooManyBytes);
        }
        fetched?;
        let passed = self.clock.moment().passed().saturating_sub(begun);
        let left_out = if passed + LONGEST_SMALL_STEP > LONGEST_FETCH {
            Err(GitError::Failed("the fetch left too little time".into()))
        } else {
            let leave_out = quarantine.leave_out_what_the_checkout_has(room);
            self.within(LONGEST_SMALL_STEP, leave_out).await
        };
        if let Err(error) = &left_out {
            tracing::warn!(%task, %error, "a fetched pack will stay in the checkout for good");
        }
        let bytes = match left_out {
            Ok(()) => quarantine.bytes().map_err(GitError::from)?,
            Err(_) => bytes,
        };
        Ok(FetchedCommit {
            bytes,
            holds_only_what_is_new: left_out.is_ok(),
            quarantine,
        })
    }

    pub async fn finish_what_was_cut_short(&self) -> Result<(), GitError> {
        let objects = self.within(LONGEST_SMALL_STEP, self.objects()).await?;
        put_back_what_is_aside(&objects)?;
        for entry in fs::read_dir(objects)? {
            let entry = entry?;
            if entry.file_type()?.is_dir()
                && is_named(&entry.file_name().to_string_lossy(), QUARANTINE)
            {
                delete_if_abandoned(&entry.path())?;
            }
        }
        Ok(())
    }

    pub async fn keep(&self, task: TaskId, name: &str, head: &CommitId) -> Result<(), GitError> {
        let name = format!("{}{name}", refs_of(task));
        let mut git = self.git();
        git.args(["update-ref", "--no-deref", &name, head.as_str()]);
        let change = answer(git, &b""[..], LONGEST_ANSWER);
        self.within(LONGEST_SMALL_STEP, change).await?;
        Ok(())
    }

    pub async fn forget(&self, task: TaskId, but: &BTreeSet<String>) -> Result<(), GitError> {
        if is_gone(self.path) {
            return Err(GitError::Failed("the checkout is missing".into()));
        }
        let prefix = refs_of(task);
        let change = async {
            let mut git = self.git();
            git.args(["for-each-ref", "--format=%(refname)", &prefix]);
            let listed = answer(git, &b""[..], MOST_LISTED_REFS).await?;
            let deleted: String = String::from_utf8_lossy(&listed)
                .lines()
                .filter(|name| {
                    let key = name.strip_prefix(&prefix);
                    key.is_some_and(|key| !but.contains(key))
                })
                .flat_map(|name| ["delete ", name, "\n"])
                .collect();
            if deleted.is_empty() {
                return Ok(());
            }
            let mut git = self.git();
            git.args(["update-ref", "--no-deref", "--stdin"]);
            answer(git, deleted.as_bytes(), LONGEST_ANSWER).await?;
            Ok(())
        };
        self.within(LONGEST_SMALL_STEP, change).await
    }

    async fn within<T>(
        &self,
        limit: Duration,
        work: impl Future<Output = Result<T, GitError>>,
    ) -> Result<T, GitError> {
        within(self.clock, limit, work).await
    }

    fn git(&self) -> process::Command {
        safe_git(self.path)
    }

    async fn quarantine(&self) -> Result<Quarantine<'a>, GitError> {
        let objects = self.objects().await?;
        Ok(Quarantine::inside(self.path, &objects)?)
    }

    async fn objects(&self) -> Result<PathBuf, GitError> {
        self.path_to(&["--git-path", "objects"]).await
    }

    pub async fn object_store(&self) -> Result<ObjectStore<'a>, GitError> {
        let find = async {
            let mut may_be_looked_through = true;
            for (setting, harmless) in HARMLESS_EXTENSIONS {
                let mut git = self.git();
                git.args(["config", "--get", setting]);
                let set = finish(git, &b""[..], LONGEST_ANSWER).await?;
                may_be_looked_through &=
                    set.found_nothing() || set.answer()?.trim_ascii_end() == harmless;
            }
            let mut git = self.git();
            git.args(["config", "--get-regexp", OF_A_PARTIAL_CLONE]);
            let set = finish(git, &b""[..], LONGEST_LISTING).await?;
            let objects = self.objects().await?;
            may_be_looked_through &= (set.found_nothing() || set.answer()?.is_empty())
                && files_in(&objects.join("pack"), "promisor")?.is_empty();
            Ok(ObjectStore {
                checkout: self.path,
                git_directory: self.path_to(&["--git-common-dir"]).await?,
                objects,
                may_be_looked_through,
            })
        };
        self.within(LONGEST_SMALL_STEP, find).await
    }

    async fn path_to(&self, place: &[&str]) -> Result<PathBuf, GitError> {
        let mut git = self.git();
        git.args(["rev-parse", "--path-format=absolute"])
            .args(place);
        let path = answer(git, &b""[..], LONGEST_ANSWER).await?;
        let path = path.strip_suffix(b"\n").unwrap_or(&path);
        Ok(path_of(path).into())
    }
}

struct Quarantine<'a> {
    checkout: &'a Path,
    objects: PathBuf,
    path: PathBuf,
    _lock: File,
}

impl<'a> Quarantine<'a> {
    fn inside(checkout: &'a Path, objects: &Path) -> io::Result<Self> {
        let path = objects.join(new_name(QUARANTINE)?);
        fs::create_dir(&path)?;
        let lock = File::create(path.join(LOCK))?;
        lock.try_lock()?;
        let quarantine = Self {
            checkout,
            objects: objects.into(),
            path,
            _lock: lock,
        };
        fs::create_dir(quarantine.path.join("info"))?;
        fs::write(quarantine.path.join("info/alternates"), "..\n")?;
        Ok(quarantine)
    }

    fn git(&self) -> process::Command {
        let mut git = safe_git(self.checkout);
        git.env("GIT_OBJECT_DIRECTORY", &self.path);
        git
    }

    async fn fetch(
        &self,
        worker: &str,
        task: TaskId,
        head: &CommitId,
        room: u64,
    ) -> Result<(), GitError> {
        let remote = format!("sandbox-{}", sandbox_name(worker));
        let Some(url) = self.setting(&format!("remote.{remote}.url")).await? else {
            return Err(GitError::Failed(format!("there is no remote {remote}")));
        };
        if self.has(head).await? && !self.was_fetched_for(task, head).await? {
            self.prove_the_sandbox_has(&remote, &url, head).await?;
        }
        let mut git = self.git();
        git.arg("-c")
            .arg(format!("remote.{remote}.followRemoteHEAD=never"))
            .args(FETCH);
        for known in [
            "heads",
            "remotes",
            "tags",
            "brig/origin",
            &format!("brig/{task}"),
        ] {
            git.arg(format!("--negotiation-tip=refs/{known}/*"));
        }
        git.args([&remote, head.as_str()]);
        answer(from_the_sandbox(&git, room), &b""[..], LONGEST_ANSWER).await?;
        Ok(())
    }

    async fn setting(&self, name: &str) -> Result<Option<String>, GitError> {
        let mut git = self.git();
        git.args(["config", "--get", name]);
        let done = finish(git, &b""[..], LONGEST_ANSWER).await?;
        let value = String::from_utf8_lossy(&done.stdout);
        let value = value.strip_suffix('\n').unwrap_or(&value);
        Ok(done.status.success().then(|| value.into()))
    }

    async fn has(&self, id: &CommitId) -> Result<bool, GitError> {
        let mut git = self.git();
        git.args(["cat-file", "-e", id.as_str()]);
        let done = finish(git, &b""[..], LONGEST_ANSWER).await?;
        Ok(done.status.success())
    }

    async fn was_fetched_for(&self, task: TaskId, head: &CommitId) -> Result<bool, GitError> {
        let mut git = self.git();
        git.args(["for-each-ref", "--contains", head.as_str(), &refs_of(task)]);
        let done = finish(git, &b""[..], MOST_LISTED_REFS).await?;
        Ok(done.status.success() && !done.stdout.is_empty())
    }

    async fn prove_the_sandbox_has(
        &self,
        remote: &str,
        url: &str,
        head: &CommitId,
    ) -> Result<(), GitError> {
        let empty = self.path.join("proof");
        let mut git = safe_git(self.checkout);
        git.args(["init", "--quiet", "--bare", "--template="])
            .arg("--object-format=sha1")
            .arg(&empty);
        answer(git, &b""[..], LONGEST_ANSWER).await?;
        let upload = format!("remote.{remote}.uploadpack");
        let upload_pack = self.setting(&upload).await?;
        let mut git = safe_git(&empty);
        git.arg("--git-dir").arg(&empty);
        git.arg("-c").arg(format!("remote.{remote}.url={url}"));
        if let Some(program) = upload_pack {
            git.arg("-c").arg(format!("{upload}={program}"));
        }
        git.args(FETCH).args(["--depth=1", remote, head.as_str()]);
        let git = from_the_sandbox(&git, MOST_FETCHED_FOR_A_CLAIM);
        answer(git, &b""[..], LONGEST_ANSWER).await?;
        Ok(fs::remove_dir_all(empty)?)
    }

    async fn leave_out_what_the_checkout_has(&self, room: u64) -> Result<(), GitError> {
        let packs = self.path.join("pack");
        let fetched = files_in(&packs, "idx")?;
        let mut ids = String::new();
        for index in &fetched {
            ids.push_str(&ids_in_file(index).await?.lines());
        }
        let mut git = safe_git(self.checkout);
        git.args(["cat-file", "--batch-check=%(objectname)", "--buffer"]);
        let looked_up = answer(git, ids.as_bytes(), usize::MAX - 1).await?;
        let looked_up = String::from_utf8_lossy(&looked_up);
        let (mut new, mut held) = (String::new(), Vec::new());
        for line in looked_up.lines() {
            match line.strip_suffix(" missing") {
                Some(id) => new.extend([id, "\n"]),
                None => held.push(line),
            }
        }
        if held.is_empty() {
            return Ok(());
        }
        renew(&self.objects, held).await?;
        let smaller = self.path.join("new");
        fs::create_dir(&smaller)?;
        if !new.is_empty() {
            let mut git = self.git();
            git.args(["pack-objects", "--quiet", "--delta-base-offset"])
                .arg(smaller.join("pack"));
            let git = with_files_of_at_most(&git, room);
            answer(git, new.as_bytes(), LONGEST_ANSWER).await?;
        }
        fs::rename(&packs, self.path.join("old"))?;
        Ok(fs::rename(smaller, packs)?)
    }

    fn bytes(&self) -> io::Result<u64> {
        let packs = match fs::read_dir(self.path.join("pack")) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(0),
            packs => packs?,
        };
        packs.map(|entry| Ok(entry?.metadata()?.len())).sum()
    }

    async fn read(
        &self,
        base: &CommitId,
        head: &CommitId,
        lowest: Option<&LowestChange<'_>>,
    ) -> Result<(String, Vec<u8>, ChangeSize), FetchError> {
        if !self.is_a_commit(head).await? {
            return Err(FetchError::HeadNotACommit);
        }
        if !self.is_a_commit(base).await? || !self.is_ancestor(base, head).await? {
            return Err(FetchError::BaseNotAnAncestor);
        }
        if let Some(lowest) = lowest {
            let mut earlier = self.first_held_by(base, lowest.builds_of_others).await?;
            if earlier.is_none() {
                earlier = self.last_whole_in(base, lowest.own_builds).await?;
            }
            if let Some(earlier) = earlier {
                return Err(FetchError::BaseHoldsAChange(earlier.clone()));
            }
        }
        let mut git = self.git();
        git.args(DIFF)
            .args(["--name-only", "-z", base.as_str(), head.as_str()]);
        let files = match answer(git, &b""[..], LONGEST_LISTING).await {
            Err(GitError::TooLong) => return Err(FetchError::TooLarge),
            files => files?,
        };
        let (fingerprint, size) =
            tokio::try_join!(self.fingerprint(base, head), self.size(base, head))?;
        Ok((fingerprint, files, size))
    }

    async fn size(&self, base: &CommitId, head: &CommitId) -> Result<ChangeSize, GitError> {
        let mut git = self.git();
        git.args(DIFF)
            .args(["--numstat", "-z", "--diff-algorithm=myers"])
            .args([base.as_str(), head.as_str()]);
        let listed = answer(git, &b""[..], 4 * LONGEST_LISTING).await?;
        Ok(size_in(&listed))
    }

    async fn first_held_by<'b>(
        &self,
        base: &CommitId,
        builds: &'b [EarlierBuild],
    ) -> Result<Option<&'b EarlierBuild>, GitError> {
        let mut starts_above = BTreeSet::new();
        for build in builds {
            if starts_above.contains(build.base.as_str()) {
                continue;
            }
            let starts_above_it = self.is_known_ancestor(base.as_str(), &build.base);
            if starts_above_it.await? == Some(true) {
                starts_above.insert(build.base.as_str());
                continue;
            }
            let latest = builds.iter().find(|latest| latest.change == build.change);
            let latest_base = latest.map_or(&build.base, |latest| &latest.base);
            for shared in self.last_shared(base, &build.head).await? {
                if self.is_known_ancestor(&shared, &build.base).await? == Some(false)
                    && self.is_known_ancestor(&shared, latest_base).await? == Some(false)
                {
                    return Ok(Some(build));
                }
            }
        }
        Ok(None)
    }

    async fn last_whole_in<'b>(
        &self,
        base: &CommitId,
        builds: &'b [EarlierBuild],
    ) -> Result<Option<&'b EarlierBuild>, GitError> {
        for build in builds.iter().filter(|build| build.head != build.base) {
            let (base_of_it, head) = (&build.base, build.head.as_str());
            if self.is_known_ancestor(head, base).await? == Some(true)
                && self.is_known_ancestor(base.as_str(), base_of_it).await? == Some(false)
            {
                return Ok(Some(build));
            }
        }
        Ok(None)
    }

    async fn last_shared(&self, one: &CommitId, other: &CommitId) -> Result<Vec<String>, GitError> {
        let mut git = self.git();
        git.args(["merge-base", "--all", one.as_str(), other.as_str()]);
        let done = finish(git, &b""[..], LONGEST_ANSWER).await?;
        let shared = String::from_utf8_lossy(&done.stdout);
        Ok(shared.lines().map(Into::into).collect())
    }

    async fn is_known_ancestor(
        &self,
        one: &str,
        other: &CommitId,
    ) -> Result<Option<bool>, GitError> {
        let mut git = self.git();
        git.args(["merge-base", "--is-ancestor", one, other.as_str()]);
        let done = finish(git, &b""[..], LONGEST_ANSWER).await?;
        Ok(done.yes_or_no().ok())
    }

    async fn is_a_commit(&self, id: &CommitId) -> Result<bool, GitError> {
        let mut git = self.git();
        let itself = format!("{id}^{{commit}}");
        git.args(["rev-parse", "--quiet", "--verify", &itself]);
        let done = finish(git, &b""[..], LONGEST_ANSWER).await?;
        Ok(done.status.success() && done.stdout.trim_ascii() == id.as_str().as_bytes())
    }

    async fn is_ancestor(&self, base: &CommitId, head: &CommitId) -> Result<bool, GitError> {
        let mut git = self.git();
        git.args(["merge-base", "--is-ancestor", base.as_str(), head.as_str()]);
        finish(git, &b""[..], LONGEST_ANSWER).await?.yes_or_no()
    }

    async fn fingerprint(&self, base: &CommitId, head: &CommitId) -> Result<String, GitError> {
        let mut diff = self.git();
        diff.args(DIFF)
            .args(["--patch", "--full-index", "--unified=3"])
            .args(["--diff-algorithm=myers", base.as_str(), head.as_str()])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        let mut diff = Running::start(diff)?;
        let patch = diff.child.stdout.take().ok_or(io::ErrorKind::BrokenPipe);
        let patch = patch.map_err(io::Error::from)?;
        let mut git = self.git();
        git.args(["patch-id", "--verbatim"]);
        let (ids, diffed) = tokio::try_join!(finish(git, patch, LONGEST_ANSWER), async {
            Ok(diff.child.wait().await?)
        })?;
        diff.has_ended();
        if !diffed.success() {
            return Err(GitError::Failed(format!("`git diff-tree`: {diffed}")));
        }
        let was_cut_short = ids.input_held_a_nul;
        let ids = String::from_utf8_lossy(&ids.answer()?).into_owned();
        let id = ids.split_whitespace().next().unwrap_or_default();
        if !was_cut_short {
            return Ok(id.into());
        }
        let mut git = self.git();
        git.args(DIFF)
            .args(["--raw", "--no-abbrev", "-z", base.as_str(), head.as_str()]);
        let blobs = answer(git, &b""[..], 2 * LONGEST_LISTING).await?;
        let digest = Sha256::digest(&blobs);
        let digest: String = digest
            .iter()
            .flat_map(|byte| [byte >> 4, byte & 0xf])
            .filter_map(|digit| char::from_digit(digit.into(), 16))
            .collect();
        Ok(format!("{id}-{digest}"))
    }

    fn let_out(&self) -> io::Result<Vec<FetchedPack>> {
        let packs = match fs::read_dir(self.path.join("pack")) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
            packs => packs?,
        };
        let mut files: Vec<PathBuf> = packs
            .map(|entry| Ok(entry?.path()))
            .collect::<io::Result<_>>()?;
        files.retain(|file| {
            let extension = file.extension().and_then(|extension| extension.to_str());
            matches!(extension, Some("pack" | "rev" | "promisor" | "idx"))
        });
        files.sort_by_key(|file| file.extension().is_some_and(|extension| extension == "idx"));
        let packs = self.objects.join("pack");
        fs::create_dir_all(&packs)?;
        let mut let_out = Vec::new();
        for file in files {
            let kept = packs.join(file.file_name().unwrap_or_default());
            if kept.exists() {
                continue;
            }
            fs::rename(&file, &kept)?;
            if kept
                .extension()
                .is_some_and(|extension| extension == "pack")
                && let Some(name) = PackName::of_file(&kept)
            {
                let modified_at = modified_at(&kept)?;
                let_out.push(FetchedPack { name, modified_at });
            }
        }
        Ok(let_out)
    }
}

impl Drop for Quarantine<'_> {
    fn drop(&mut self) {
        if let Err(error) = fs::remove_dir_all(&self.path) {
            let path = self.path.display();
            tracing::warn!(%path, %error, "could not delete what was fetched and not kept");
        }
    }
}

fn size_in(listed: &[u8]) -> ChangeSize {
    let mut size = ChangeSize::default();
    for file in listed.split(|&byte| byte == 0) {
        let mut counts = file.splitn(3, |&byte| byte == b'\t').map(str::from_utf8);
        let (Some(Ok(added)), Some(Ok(removed)), Some(_)) =
            (counts.next(), counts.next(), counts.next())
        else {
            continue;
        };
        size.files += 1;
        if let (Ok(added), Ok(removed)) = (added.parse::<u64>(), removed.parse::<u64>()) {
            size.lines_added += added;
            size.lines_removed += removed;
        } else {
            size.files_not_counted += 1;
        }
    }
    size
}

pub async fn within<T, E: From<GitError>>(
    clock: &Clock,
    limit: Duration,
    work: impl Future<Output = Result<T, E>>,
) -> Result<T, E> {
    tokio::select! {
        done = work => done,
        () = clock.sleep(limit) => Err(GitError::TimedOut(limit).into()),
    }
}

pub fn ref_of_a_report(task: TaskId) -> String {
    format!("{}{OF_A_REPORT}", refs_of(task))
}

fn refs_of(task: TaskId) -> String {
    format!("refs/brig/{task}/")
}

pub fn safe_git(directory: &Path) -> process::Command {
    let mut git = git_in(directory);
    for setting in SETTINGS {
        git.args(["-c", setting]);
    }
    git.args(["--no-replace-objects", "--literal-pathspecs"])
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_NO_LAZY_FETCH", "1")
        .env("GIT_ALLOC_LIMIT", "1g")
        .env("LC_ALL", "C");
    git
}

pub fn new_name(prefix: &str) -> io::Result<String> {
    let mut bits = [0; 8];
    getrandom::fill(&mut bits)?;
    Ok(format!("{prefix}{:016x}", u64::from_ne_bytes(bits)))
}

pub fn is_named(name: &str, prefix: &str) -> bool {
    let bits = name.strip_prefix(prefix);
    bits.is_some_and(|bits| bits.len() == 16 && bits.chars().all(|bit| bit.is_ascii_hexdigit()))
}

fn delete_if_abandoned(quarantine: &Path) -> io::Result<()> {
    let lock = match File::open(quarantine.join(LOCK)) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        lock => lock?,
    };
    match lock.try_lock() {
        Ok(()) => fs::remove_dir_all(quarantine),
        Err(TryLockError::WouldBlock) => Ok(()),
        Err(TryLockError::Error(error)) => Err(error),
    }
}

fn from_the_sandbox(git: &process::Command, largest_file: u64) -> process::Command {
    let mut limited = with_files_of_at_most(git, largest_file);
    limited.env_remove("SSH_AUTH_SOCK");
    limited
}

fn with_files_of_at_most(git: &process::Command, largest_file: u64) -> process::Command {
    let mut limited = process::Command::new("sh");
    limited
        .args(["-c", WITH_FILES_OF_AT_MOST])
        .arg((largest_file / BLOCK).to_string())
        .arg(git.get_program())
        .args(git.get_args());
    for (name, value) in git.get_envs() {
        match value {
            Some(value) => limited.env(name, value),
            None => limited.env_remove(name),
        };
    }
    limited
}

pub struct Done {
    status: ExitStatus,
    stdout: Vec<u8>,
    stderr: Vec<u8>,
    input_held_a_nul: bool,
}

impl Done {
    fn failure(&self) -> GitError {
        let said = String::from_utf8_lossy(&self.stderr);
        let said: String = said
            .trim()
            .escape_debug()
            .take(MOST_CHARACTERS_LOGGED)
            .collect();
        GitError::Failed(format!("{}: {said}", self.status))
    }

    pub fn found_nothing(&self) -> bool {
        self.status.code() == Some(1)
    }

    fn yes_or_no(&self) -> Result<bool, GitError> {
        match self.status.code() {
            Some(0) => Ok(true),
            Some(1) => Ok(false),
            _ => Err(self.failure()),
        }
    }

    pub fn answer(self) -> Result<Vec<u8>, GitError> {
        if self.status.success() {
            Ok(self.stdout)
        } else {
            Err(self.failure())
        }
    }
}

struct Running {
    child: Child,
    group: Option<Pid>,
}

impl Running {
    fn start(mut command: process::Command) -> io::Result<Self> {
        command.process_group(0);
        let child = Command::from(command).spawn()?;
        let group = child.id().and_then(|id| i32::try_from(id).ok());
        Ok(Self {
            child,
            group: group.and_then(Pid::from_raw),
        })
    }

    fn has_ended(&mut self) {
        self.group = None;
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        let Some(group) = self.group else {
            return;
        };
        let _ = kill_process_group(group, Signal::TERM);
        let has_ended = WaitIdOptions::EXITED | WaitIdOptions::NOWAIT | WaitIdOptions::NOHANG;
        for _ in 0..LOOKS_BEFORE_IT_IS_KILLED {
            if !matches!(waitid(WaitId::Pid(group), has_ended), Ok(None)) {
                break;
            }
            thread::sleep(BETWEEN_LOOKS);
        }
        let _ = kill_process_group(group, Signal::KILL);
    }
}

pub async fn answer(
    git: process::Command,
    input: impl AsyncRead + Unpin,
    most: usize,
) -> Result<Vec<u8>, GitError> {
    finish(git, input, most).await?.answer()
}

pub async fn finish(
    mut git: process::Command,
    input: impl AsyncRead + Unpin,
    most: usize,
) -> Result<Done, GitError> {
    git.stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut running = Running::start(git)?;
    let (stdin, stdout, stderr) = (
        running.child.stdin.take(),
        running.child.stdout.take(),
        running.child.stderr.take(),
    );
    let (status, input_held_a_nul, stdout, stderr) = tokio::try_join!(
        async { Ok(running.child.wait().await?) },
        send(stdin, input),
        read_at_most(most, stdout),
        read_the_end(stderr),
    )?;
    running.has_ended();
    Ok(Done {
        status,
        stdout,
        stderr,
        input_held_a_nul,
    })
}

pub async fn converse<T>(
    mut git: process::Command,
    tell: impl AsyncFnOnce(&mut ChildStdin) -> Result<(), GitError>,
    hear: impl AsyncFnOnce(ChildStdout) -> Result<T, GitError>,
) -> Result<T, GitError> {
    git.stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut running = Running::start(git)?;
    let pipes = running.child.stdin.take().zip(running.child.stdout.take());
    let (mut stdin, stdout) = pipes.ok_or_else(|| io::Error::from(io::ErrorKind::BrokenPipe))?;
    let stderr = running.child.stderr.take();
    let (status, (), heard, stderr) = tokio::try_join!(
        async { Ok(running.child.wait().await?) },
        async move {
            match tell(&mut stdin).await {
                Err(GitError::Io(error)) if error.kind() == io::ErrorKind::BrokenPipe => Ok(()),
                told => told,
            }
        },
        hear(stdout),
        read_the_end(stderr),
    )?;
    running.has_ended();
    let done = Done {
        status,
        stdout: Vec::new(),
        stderr,
        input_held_a_nul: false,
    };
    done.answer()?;
    Ok(heard)
}

async fn send(
    stdin: Option<ChildStdin>,
    mut input: impl AsyncRead + Unpin,
) -> Result<bool, GitError> {
    let mut held_a_nul = false;
    let Some(mut stdin) = stdin else {
        return Ok(held_a_nul);
    };
    let mut bytes = Vec::with_capacity(LONGEST_ANSWER);
    while input.read_buf(&mut bytes).await? > 0 {
        held_a_nul |= bytes.contains(&0);
        match stdin.write_all(&bytes).await {
            Err(error) if error.kind() == io::ErrorKind::BrokenPipe => break,
            sent => sent?,
        }
        bytes.clear();
    }
    Ok(held_a_nul)
}

async fn read_at_most(
    most: usize,
    stream: Option<impl AsyncRead + Unpin>,
) -> Result<Vec<u8>, GitError> {
    let mut bytes = Vec::new();
    if let Some(stream) = stream {
        let one_more = u64::try_from(most).unwrap_or(u64::MAX).saturating_add(1);
        stream.take(one_more).read_to_end(&mut bytes).await?;
    }
    if bytes.len() > most {
        return Err(GitError::TooLong);
    }
    Ok(bytes)
}

async fn read_the_end(stream: Option<impl AsyncRead + Unpin>) -> Result<Vec<u8>, GitError> {
    let mut end = Vec::new();
    if let Some(mut stream) = stream {
        while stream.read_buf(&mut end).await? > 0 {
            let too_many = end.len().saturating_sub(LONGEST_ANSWER);
            end.drain(..too_many);
        }
    }
    Ok(end)
}
