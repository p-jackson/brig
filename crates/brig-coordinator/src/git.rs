use std::collections::BTreeSet;
use std::fs;
use std::io;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{self, ExitStatus, Stdio};
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use brig_domain::{ChangeKey, CommitId, TaskId, sandbox_name};
use rustix::process::{Pid, Signal, kill_process_group};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWriteExt};
use tokio::process::{Child, ChildStdin, Command};

use crate::Clock;
use crate::checkout::{git_in, path_of};

pub const LONGEST_FETCH: Duration = Duration::from_secs(60);
const LONGEST_READ: Duration = Duration::from_secs(20);
const LONGEST_SMALL_STEP: Duration = Duration::from_secs(3);
const LONGEST_LISTING: usize = 8 * 1024 * 1024;
const LONGEST_ANSWER: usize = 64 * 1024;
const MOST_TRIES_TO_DELETE: usize = 10;
const MOST_CHARACTERS_LOGGED: usize = 1_000;
const MOST_LISTED_REFS: usize = 1024 * 1024;
const WITH_FILES_OF_AT_MOST_1_GIB: &str = r#"ulimit -f 2097152; exec "$@""#;
const SETTINGS: [&str; 10] = [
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
    #[error("the head is not a commit")]
    HeadNotACommit,
    #[error("the base is not an ancestor of the head")]
    BaseNotAnAncestor,
    #[error("the diff touches too many files")]
    TooManyFiles,
    #[error(transparent)]
    Git(#[from] GitError),
}

pub struct Fetched {
    pub fingerprint: String,
    pub files: Vec<u8>,
}

#[derive(Default)]
pub struct Fetches(Mutex<BTreeSet<i64>>);

pub struct OneFetch<'a> {
    of: &'a Fetches,
    worker: i64,
}

impl Fetches {
    pub fn begin(&self, worker: i64) -> Option<OneFetch<'_>> {
        let mut workers = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        workers
            .insert(worker)
            .then(|| OneFetch { of: self, worker })
    }
}

impl Drop for OneFetch<'_> {
    fn drop(&mut self) {
        let mut workers = self.of.0.lock().unwrap_or_else(PoisonError::into_inner);
        workers.remove(&self.worker);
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
        base: &CommitId,
        head: &CommitId,
    ) -> Result<Fetched, FetchError> {
        let quarantine = self.within(LONGEST_SMALL_STEP, self.quarantine()).await?;
        let fetch = quarantine.fetch(worker, head);
        self.within(LONGEST_FETCH, fetch).await?;
        let read = async {
            let fetched = quarantine.read(base, head).await?;
            quarantine.let_out().map_err(GitError::from)?;
            Ok(fetched)
        };
        tokio::select! {
            fetched = read => fetched,
            () = self.clock.sleep(LONGEST_READ) => Err(GitError::TimedOut(LONGEST_READ).into()),
        }
    }

    pub async fn keep(
        &self,
        task: TaskId,
        change: &ChangeKey,
        head: &CommitId,
    ) -> Result<(), GitError> {
        let name = format!("{}{change}", refs_of(task));
        let mut git = self.git();
        git.args(["update-ref", "--no-deref", &name, head.as_str()]);
        let change = answer(git, b"", LONGEST_ANSWER);
        self.within(LONGEST_SMALL_STEP, change).await?;
        Ok(())
    }

    pub async fn forget(&self, task: TaskId, but: &BTreeSet<String>) -> Result<(), GitError> {
        let prefix = refs_of(task);
        let change = async {
            let mut git = self.git();
            git.args(["for-each-ref", "--format=%(refname)", &prefix]);
            let listed = answer(git, b"", MOST_LISTED_REFS).await?;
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

    pub async fn collect_garbage(&self) -> Result<(), GitError> {
        let mut git = git_in(self.path);
        git.args(["-c", "core.hooksPath=/dev/null", "gc", "--auto", "--quiet"]);
        let collected = answer(git, b"", LONGEST_ANSWER);
        self.within(LONGEST_READ, collected).await?;
        Ok(())
    }

    async fn within<T>(
        &self,
        limit: Duration,
        work: impl Future<Output = Result<T, GitError>>,
    ) -> Result<T, GitError> {
        tokio::select! {
            done = work => done,
            () = self.clock.sleep(limit) => Err(GitError::TimedOut(limit)),
        }
    }

    fn git(&self) -> process::Command {
        safe_git(self.path)
    }

    async fn quarantine(&self) -> Result<Quarantine<'a>, GitError> {
        let mut git = self.git();
        git.args([
            "rev-parse",
            "--path-format=absolute",
            "--git-path",
            "objects",
        ]);
        let objects = answer(git, b"", LONGEST_ANSWER).await?;
        let objects = objects.strip_suffix(b"\n").unwrap_or(&objects);
        Ok(Quarantine::inside(self.path, path_of(objects))?)
    }
}

struct Quarantine<'a> {
    checkout: &'a Path,
    objects: PathBuf,
    path: PathBuf,
}

impl<'a> Quarantine<'a> {
    fn inside(checkout: &'a Path, objects: &Path) -> io::Result<Self> {
        let mut bits = [0; 8];
        getrandom::fill(&mut bits)?;
        let name = format!("tmp_objdir-brig-{:016x}", u64::from_ne_bytes(bits));
        let quarantine = Self {
            checkout,
            objects: objects.into(),
            path: objects.join(name),
        };
        fs::create_dir(&quarantine.path)?;
        fs::create_dir(quarantine.path.join("info"))?;
        fs::write(quarantine.path.join("info/alternates"), "..\n")?;
        Ok(quarantine)
    }

    fn git(&self) -> process::Command {
        let mut git = safe_git(self.checkout);
        git.env("GIT_OBJECT_DIRECTORY", &self.path);
        git
    }

    async fn fetch(&self, worker: &str, head: &CommitId) -> Result<(), GitError> {
        let remote = format!("sandbox-{}", sandbox_name(worker));
        let mut git = self.git();
        git.args(["config", "--get", &format!("remote.{remote}.url")]);
        if !finish(git, b"", LONGEST_ANSWER).await?.status.success() {
            return Err(GitError::Failed(format!("there is no remote {remote}")));
        }
        let mut git = self.git();
        git.arg("-c")
            .arg(format!("remote.{remote}.followRemoteHEAD=never"))
            .args([
                "fetch",
                "--quiet",
                "--refmap=",
                "--no-tags",
                "--no-prune",
                "--no-write-fetch-head",
                "--no-recurse-submodules",
                "--no-auto-maintenance",
                &remote,
                head.as_str(),
            ]);
        let mut git = with_small_files(&git);
        git.env_remove("SSH_AUTH_SOCK");
        answer(git, b"", LONGEST_ANSWER).await?;
        Ok(())
    }

    async fn read(&self, base: &CommitId, head: &CommitId) -> Result<Fetched, FetchError> {
        if !self.is_a_commit(head).await? {
            return Err(FetchError::HeadNotACommit);
        }
        if !self.is_a_commit(base).await? || !self.is_ancestor(base, head).await? {
            return Err(FetchError::BaseNotAnAncestor);
        }
        let mut git = self.git();
        git.args(DIFF)
            .args(["--name-only", "-z", base.as_str(), head.as_str()]);
        let files = match answer(git, b"", LONGEST_LISTING).await {
            Err(GitError::TooLong) => return Err(FetchError::TooManyFiles),
            files => files?,
        };
        let fingerprint = self.fingerprint(base, head).await?;
        Ok(Fetched { fingerprint, files })
    }

    async fn is_a_commit(&self, id: &CommitId) -> Result<bool, GitError> {
        let mut git = self.git();
        let itself = format!("{id}^{{commit}}");
        git.args(["rev-parse", "--quiet", "--verify", &itself]);
        let done = finish(git, b"", LONGEST_ANSWER).await?;
        Ok(done.status.success() && done.stdout.trim_ascii() == id.as_str().as_bytes())
    }

    async fn is_ancestor(&self, base: &CommitId, head: &CommitId) -> Result<bool, GitError> {
        let mut git = self.git();
        git.args(["merge-base", "--is-ancestor", base.as_str(), head.as_str()]);
        let done = finish(git, b"", LONGEST_ANSWER).await?;
        match done.status.code() {
            Some(0) => Ok(true),
            Some(1) => Ok(false),
            _ => Err(done.failure()),
        }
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
        let patch: Stdio = patch.map_err(io::Error::from)?.try_into()?;
        let mut git = self.git();
        git.args(["patch-id", "--verbatim"]);
        let (ids, diffed) = tokio::try_join!(finish_reading(git, patch, LONGEST_ANSWER), async {
            Ok(diff.child.wait().await?)
        })?;
        diff.has_ended();
        if !diffed.success() {
            return Err(GitError::Failed(format!("`git diff-tree`: {diffed}")));
        }
        let ids = String::from_utf8_lossy(&ids.answer()?).into_owned();
        let id = ids.split_whitespace().next();
        Ok(id.unwrap_or_default().into())
    }

    fn let_out(&self) -> io::Result<()> {
        let packs = match fs::read_dir(self.path.join("pack")) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
            packs => packs?,
        };
        let mut files: Vec<PathBuf> = packs
            .map(|entry| Ok(entry?.path()))
            .collect::<io::Result<_>>()?;
        files.retain(|file| {
            let extension = file.extension().and_then(|extension| extension.to_str());
            matches!(extension, Some("pack" | "rev" | "idx"))
        });
        files.sort_by_key(|file| file.extension().is_some_and(|extension| extension == "idx"));
        let packs = self.objects.join("pack");
        fs::create_dir_all(&packs)?;
        for file in files {
            let kept = packs.join(file.file_name().unwrap_or_default());
            if !kept.exists() {
                fs::rename(&file, kept)?;
            }
        }
        Ok(())
    }
}

impl Drop for Quarantine<'_> {
    fn drop(&mut self) {
        let mut tries = (0..MOST_TRIES_TO_DELETE).map(|_| fs::remove_dir_all(&self.path));
        let is_used_no_more = |tried: &io::Result<()>| {
            let kind = tried.as_ref().err().map(io::Error::kind);
            kind != Some(io::ErrorKind::DirectoryNotEmpty)
        };
        let deleted = tries.find(is_used_no_more);
        let deleted = deleted.unwrap_or_else(|| Err(io::ErrorKind::DirectoryNotEmpty.into()));
        if let Err(error) = deleted {
            let path = self.path.display();
            tracing::warn!(%path, %error, "could not delete what was fetched and not kept");
        }
    }
}

fn refs_of(task: TaskId) -> String {
    format!("refs/brig/{task}/")
}

fn safe_git(directory: &Path) -> process::Command {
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

fn with_small_files(git: &process::Command) -> process::Command {
    let mut limited = process::Command::new("sh");
    limited
        .args(["-c", WITH_FILES_OF_AT_MOST_1_GIB, "sh"])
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

struct Done {
    status: ExitStatus,
    stdout: Vec<u8>,
    stderr: Vec<u8>,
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

    fn answer(self) -> Result<Vec<u8>, GitError> {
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
        if let Some(group) = self.group {
            let _ = kill_process_group(group, Signal::KILL);
        }
    }
}

async fn answer(git: process::Command, input: &[u8], most: usize) -> Result<Vec<u8>, GitError> {
    finish(git, input, most).await?.answer()
}

async fn finish(mut git: process::Command, input: &[u8], most: usize) -> Result<Done, GitError> {
    git.stdin(Stdio::piped());
    finish_with(git, input, most).await
}

async fn finish_reading(
    mut git: process::Command,
    input: Stdio,
    most: usize,
) -> Result<Done, GitError> {
    git.stdin(input);
    finish_with(git, b"", most).await
}

async fn finish_with(
    mut git: process::Command,
    input: &[u8],
    most: usize,
) -> Result<Done, GitError> {
    git.stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut running = Running::start(git)?;
    let (stdin, stdout, stderr) = (
        running.child.stdin.take(),
        running.child.stdout.take(),
        running.child.stderr.take(),
    );
    let (status, (), stdout, stderr) = tokio::try_join!(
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
    })
}

async fn send(stdin: Option<ChildStdin>, input: &[u8]) -> Result<(), GitError> {
    if let Some(mut stdin) = stdin {
        match stdin.write_all(input).await {
            Err(error) if error.kind() == io::ErrorKind::BrokenPipe => {}
            sent => sent?,
        }
    }
    Ok(())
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
