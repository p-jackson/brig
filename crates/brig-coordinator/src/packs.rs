use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet};
use std::error::Error;
use std::ffi::OsStr;
use std::fs::{self, File, TryLockError};
use std::io::{self, ErrorKind, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::process;
use std::str::FromStr;
use std::time::Duration;

use brig_domain::CommitId;
use jiff::Timestamp;
use rustix::fs::{AtFlags, CWD, Timespec, Timestamps, UTIME_NOW, utimensat};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::ChildStdin;
use tokio::task::{spawn_blocking, yield_now};

use crate::git::{
    GitError, LOCK, QUARANTINE, RegisteredCheckout, converse, is_named, new_name, safe_git, within,
};
use crate::review_worktree::is_gone;
use crate::store::RecordedPack;
use crate::{Coordinator, StoreError};

const ASIDE: &str = "brig-checking-";
const LONGEST_TIDY: Duration = Duration::from_mins(20);
const SETTLES_WITHIN: Duration = Duration::from_mins(1);
const BEFORE_ANOTHER_LOOK: Duration = Duration::from_hours(1);
const KEPT_ONCE_TOUCHED: Duration = Duration::from_hours(14 * 24);
const LARGEST_TEXT: u64 = 256 * 1024 * 1024;
const ID_BYTES: usize = 20;
const FEWEST_DIGITS: usize = 7;
const IDS_AT_ONCE: usize = 1024;
const OF_A_PACK: [&str; 3] = ["pack", "rev", "idx"];
const WITHOUT_ROOTS: [&str; 5] = ["hooks", "info/refs", "lfs", "modules", "objects"];
const AT_WORK: [&str; 3] = ["rebase-apply", "rebase-merge", "sequencer"];
const START_OF_AN_INDEX_OF_FILES: &[u8] = b"DIRC";
const START_OF_A_SHARED_INDEX: &str = "sharedindex.";
const INDEX_START: [u8; 8] = [0xff, b't', b'O', b'c', 0, 0, 0, 2];
const COUNT_IN_VERSION_1_AT: usize = 255 * 4;
const COUNT_AT: usize = 8 + COUNT_IN_VERSION_1_AT;
const IDS_AT: usize = COUNT_AT + 4;
const WALK: [&str; 7] = [
    "rev-list",
    "--objects",
    "--no-object-names",
    "--all",
    "--reflog",
    "--indexed-objects",
    "--stdin",
];

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct PackName(String);

#[derive(Debug, thiserror::Error)]
#[error("a pack is named by {} lower-case hex digits", 2 * ID_BYTES)]
pub struct NotAPackName;

impl PackName {
    pub fn as_str(&self) -> &str {
        &self.0
    }

    pub fn of_file(path: &Path) -> Option<Self> {
        let stem = path.file_stem()?.to_str()?;
        stem.strip_prefix("pack-")?.parse().ok()
    }

    fn file(&self, extension: &str) -> String {
        format!("pack-{}.{extension}", self.0)
    }

    fn is_the_checksum(&self, bytes: &[u8]) -> bool {
        bytes.len() == ID_BYTES && starts_with_digits(bytes, self.0.as_bytes())
    }
}

impl FromStr for PackName {
    type Err = NotAPackName;

    fn from_str(text: &str) -> Result<Self, NotAPackName> {
        let is_one = text.parse::<CommitId>().is_ok();
        is_one.then(|| Self(text.into())).ok_or(NotAPackName)
    }
}

#[derive(Debug, PartialEq, Eq)]
pub struct FetchedPack {
    pub name: PackName,
    pub modified_at: Timestamp,
}

#[derive(Debug, thiserror::Error)]
enum PacksError {
    #[error("{} is there, so git may be running", .0.display())]
    Busy(PathBuf),
    #[error(transparent)]
    Git(#[from] GitError),
    #[error(transparent)]
    Store(#[from] StoreError),
}

impl From<io::Error> for PacksError {
    fn from(error: io::Error) -> Self {
        Self::Git(error.into())
    }
}

pub struct ObjectStore<'a> {
    pub checkout: &'a Path,
    pub git_directory: PathBuf,
    pub objects: PathBuf,
    pub may_be_looked_through: bool,
}

pub struct Ids(Vec<[u8; ID_BYTES]>);

struct Candidate {
    modified_at_ms: i64,
    ids: Ids,
    records: Vec<i64>,
}

type Candidates = BTreeMap<PackName, Candidate>;

#[derive(Debug, PartialEq, Eq)]
enum Tidied {
    Done,
    LookAgainSoon,
}

impl Coordinator {
    pub(crate) async fn tidy_up_packs_when_told(&self) -> ! {
        loop {
            self.packs_to_tidy.notified().await;
            while self.tidy_up_packs().await {
                tokio::select! {
                    () = self.packs_to_tidy.notified() => {}
                    () = self.clock.sleep(BEFORE_ANOTHER_LOOK) => {}
                }
            }
        }
    }

    pub(crate) async fn tidy_up_packs(&self) -> bool {
        let recorded = match self.store.packs_to_tidy().await {
            Ok(recorded) => recorded,
            Err(error) => {
                let error: &dyn Error = &error;
                tracing::warn!(error, "could not find the packs that ended Tasks left");
                return false;
            }
        };
        if !recorded.is_empty() {
            self.say_which_checkouts_are_missing().await;
        }
        let mut look_again_soon = false;
        for of_one in recorded.chunk_by(|one, next| one.checkout == next.checkout) {
            let Some(RecordedPack { checkout, .. }) = of_one.first() else {
                continue;
            };
            let tidy = self.tidy_up_packs_in(checkout, of_one);
            let tidied = Box::pin(within(&self.clock, LONGEST_TIDY, tidy)).await;
            let checkout = checkout.display();
            match tidied {
                Ok(Tidied::Done) => {}
                Ok(Tidied::LookAgainSoon) => look_again_soon = true,
                Err(error @ PacksError::Busy(_)) => {
                    tracing::info!(%checkout, %error, "left the packs of ended Tasks for later");
                    look_again_soon = true;
                }
                Err(error) => {
                    let error: &dyn Error = &error;
                    tracing::warn!(%checkout, error, "kept the packs of ended Tasks");
                }
            }
        }
        look_again_soon
    }

    async fn tidy_up_packs_in(
        &self,
        checkout: &Path,
        recorded: &[RecordedPack],
    ) -> Result<Tidied, PacksError> {
        if is_gone(checkout) {
            return Err(GitError::Failed("the checkout is missing".into()).into());
        }
        let registered = RegisteredCheckout::at(&self.clock, checkout);
        let store = registered.object_store().await?;
        put_back_what_is_aside(&store.objects)?;
        if !store.may_be_looked_through || self.may_be_borrowed_from(checkout).await? {
            return Ok(Tidied::Done);
        }
        let begun = self.fetches.begun();
        let (mut candidates, gone) = self.candidates(&store, recorded).await?;
        if !gone.is_empty() {
            self.store.forget_packs(&gone).await?;
        }
        while !candidates.is_empty() {
            let needed = self.needed(&store, &candidates, None).await?;
            if needed.is_empty() {
                break;
            }
            candidates.retain(|name, _| !needed.contains(name));
        }
        if candidates.is_empty() {
            return Ok(Tidied::Done);
        }
        let take = || Aside::take(&store.objects, candidates.keys());
        let Some(aside) = self.fetches.if_none_since(begun, take) else {
            return Ok(Tidied::LookAgainSoon);
        };
        let aside = aside?;
        self.clock.sleep(SETTLES_WITHIN).await;
        let needed = self.needed(&store, &candidates, Some(&aside.path)).await?;
        if !needed.is_empty() {
            return Ok(Tidied::LookAgainSoon);
        }
        if self.may_be_borrowed_from(checkout).await? {
            return Ok(Tidied::Done);
        }
        aside.delete()?;
        let packs = candidates.len();
        let checkout = checkout.display();
        tracing::info!(%checkout, packs, "deleted packs of ended Tasks that nothing needs");
        let records = candidates.into_values().flat_map(|pack| pack.records);
        self.store
            .forget_packs(&records.collect::<Vec<_>>())
            .await?;
        Ok(Tidied::Done)
    }

    async fn say_which_checkouts_are_missing(&self) {
        let checkouts = self.store.checkouts_with_sandboxes().await;
        for checkout in checkouts.unwrap_or_default() {
            if let Err(error) = fs::canonicalize(&checkout) {
                let checkout = checkout.display();
                tracing::warn!(
                    %checkout,
                    %error,
                    "the checkout of a Worker can't be found, so no pack is deleted in any checkout"
                );
            }
        }
    }

    async fn may_be_borrowed_from(&self, checkout: &Path) -> Result<bool, PacksError> {
        let here = fs::canonicalize(checkout)?;
        let of_sandboxes = self.store.checkouts_with_sandboxes().await?;
        let mut of_sandboxes = of_sandboxes.iter().map(fs::canonicalize);
        Ok(of_sandboxes.any(|place| place.map_or(true, |place| place == here)))
    }

    async fn candidates(
        &self,
        store: &ObjectStore<'_>,
        recorded: &[RecordedPack],
    ) -> Result<(Candidates, Vec<i64>), PacksError> {
        let packs = store.objects.join("pack");
        let (mut candidates, mut gone) = (Candidates::new(), Vec::new());
        for pack in recorded {
            let id = pack.id;
            let Ok(name) = pack.name.parse::<PackName>() else {
                tracing::warn!(id, "a recorded pack has a name that is not one");
                continue;
            };
            if let Some(candidate) = candidates.get_mut(&name) {
                candidate.records.push(id);
                continue;
            }
            let extensions = extensions_of(&packs, &name)?;
            if extensions.is_empty() {
                gone.push(id);
                continue;
            }
            let is_as_it_came = ["pack", "idx"].iter().all(|it| extensions.contains(*it))
                && extensions.iter().all(|it| OF_A_PACK.contains(&&**it));
            if !is_as_it_came || self.was_touched(&packs, &name, pack.modified_at_ms)? {
                continue;
            }
            match ids_of_pack(&packs, &name).await {
                Ok(ids) => {
                    let candidate = Candidate {
                        modified_at_ms: pack.modified_at_ms,
                        ids,
                        records: vec![id],
                    };
                    candidates.insert(name, candidate);
                }
                Err(error) => {
                    let name = name.as_str();
                    tracing::warn!(name, %error, "kept a pack that could not be read");
                }
            }
        }
        Ok((candidates, gone))
    }

    fn was_touched(&self, packs: &Path, name: &PackName, recorded_ms: i64) -> io::Result<bool> {
        let modified_at = modified_at(&packs.join(name.file("pack")))?;
        let age = Duration::try_from(self.clock.now().duration_since(modified_at));
        let is_old = age.is_ok_and(|age| age > KEPT_ONCE_TOUCHED);
        Ok(modified_at.as_millisecond() != recorded_ms && !is_old)
    }

    async fn needed(
        &self,
        store: &ObjectStore<'_>,
        candidates: &Candidates,
        aside: Option<&Path>,
    ) -> Result<BTreeSet<PackName>, PacksError> {
        let mut needed = BTreeSet::new();
        if let Some(aside) = aside {
            let (now, packs) = (store.objects.join("pack"), aside.join("pack"));
            for (name, pack) in candidates {
                if !extensions_of(&now, name)?.is_empty()
                    || self.was_touched(&packs, name, pack.modified_at_ms)?
                {
                    needed.insert(name.clone());
                }
            }
        }
        for commit in self.store.commits_of_untidied_claims().await? {
            add_holders(&mut needed, candidates, commit.as_bytes());
        }
        store.add_listed(&mut needed, candidates).await?;
        store.add_mentioned(&mut needed, candidates).await?;
        if needed.is_empty() {
            needed = store.reached(candidates, aside).await?;
        }
        Ok(needed)
    }
}

fn add_holders(needed: &mut BTreeSet<PackName>, candidates: &Candidates, digits: &[u8]) {
    let holders = candidates.iter().filter(|(_, pack)| pack.ids.hold(digits));
    needed.extend(holders.map(|(name, _)| name.clone()));
}

impl ObjectStore<'_> {
    async fn add_listed(
        &self,
        needed: &mut BTreeSet<PackName>,
        candidates: &Candidates,
    ) -> Result<(), PacksError> {
        let (packs, info) = (self.objects.join("pack"), self.objects.join("info"));
        let mut indexes = vec![packs.join("multi-pack-index")];
        indexes.extend(files_in(&packs.join("multi-pack-index.d"), "midx")?);
        for index in indexes {
            let Some(bytes) = read(&index).await? else {
                continue;
            };
            let names = chunk(&bytes, b"MIDX", 12, b"PNAM").ok_or_else(|| odd(&index))?;
            for name in names.split(|&byte| byte == 0) {
                let name = str::from_utf8(name).map_err(|_| odd(&index))?;
                let name = PackName::of_file(Path::new(name));
                needed.extend(name.filter(|name| candidates.contains_key(name)));
            }
        }
        let mut graphs = vec![info.join("commit-graph")];
        graphs.extend(files_in(&info.join("commit-graphs"), "graph")?);
        for graph in graphs {
            let Some(bytes) = read(&graph).await? else {
                continue;
            };
            let commits = chunk(&bytes, b"CGPH", 8, b"OIDL").ok_or_else(|| odd(&graph))?;
            let (commits, _) = commits.as_chunks::<ID_BYTES>();
            let holders = candidates.iter().filter(|(_, pack)| {
                commits
                    .iter()
                    .any(|id| pack.ids.0.binary_search(id).is_ok())
            });
            needed.extend(holders.map(|(name, _)| name.clone()));
        }
        Ok(())
    }

    async fn add_mentioned(
        &self,
        needed: &mut BTreeSet<PackName>,
        candidates: &Candidates,
    ) -> Result<(), PacksError> {
        for place in ["", "pack", "info", "info/commit-graphs"] {
            if let Some(lock) = files_in(&self.objects.join(place), "lock")?.pop() {
                return Err(PacksError::Busy(lock));
            }
        }
        self.refuse_when_a_submodule_may_borrow()?;
        let mut waiting = vec![self.git_directory.clone()];
        while let Some(directory) = waiting.pop() {
            let entries = match fs::read_dir(&directory) {
                Err(error) if error.kind() == ErrorKind::NotFound => continue,
                entries => entries?,
            };
            for entry in entries {
                let entry = entry?;
                let path = entry.path();
                let inside = path.strip_prefix(&self.git_directory);
                if inside.is_ok_and(|inside| WITHOUT_ROOTS.iter().any(|it| inside == *it)) {
                    continue;
                }
                let name = entry.file_name();
                let is_at_work = name == "gc.pid" || AT_WORK.iter().any(|it| name == *it);
                let is_busy = is_at_work && self.is_of_a_worktree(&directory);
                if is_busy || path.extension() == Some(OsStr::new("lock")) {
                    return Err(PacksError::Busy(path));
                }
                let is_a_link = path.is_symlink();
                let found = match fs::metadata(&path) {
                    Err(error) if error.kind() == ErrorKind::NotFound => continue,
                    found => found?,
                };
                if found.is_dir() && is_a_link {
                    let path = path.display();
                    let odd = format!("{path} is a symbolic link to a directory");
                    return Err(GitError::Failed(odd).into());
                }
                if found.is_dir() {
                    waiting.push(path);
                } else if found.is_file() {
                    if found.len() > LARGEST_TEXT {
                        let odd = format!("{} is too large to look through", path.display());
                        return Err(GitError::Failed(odd).into());
                    }
                    let text = read(&path).await?.unwrap_or_default();
                    if text.starts_with(START_OF_AN_INDEX_OF_FILES) && !self.git_reads(&path) {
                        return Err(odd(&path).into());
                    }
                    let words = text.split(|byte| !byte.is_ascii_hexdigit());
                    for word in words.filter(|word| word.len() >= FEWEST_DIGITS) {
                        add_holders(needed, candidates, word);
                    }
                }
            }
        }
        Ok(())
    }

    fn is_of_a_worktree(&self, directory: &Path) -> bool {
        directory == self.git_directory
            || directory.parent() == Some(&self.git_directory.join("worktrees"))
    }

    fn git_reads(&self, index: &Path) -> bool {
        let name = index.file_name().unwrap_or_default().to_string_lossy();
        let directory = index.parent().unwrap_or(index);
        name.starts_with(START_OF_A_SHARED_INDEX)
            || name == "index" && self.is_of_a_worktree(directory)
    }

    fn refuse_when_a_submodule_may_borrow(&self) -> Result<(), PacksError> {
        let modules = self.git_directory.join("modules");
        if modules.is_symlink() {
            return Err(odd(&modules).into());
        }
        let mut waiting = vec![modules];
        while let Some(directory) = waiting.pop() {
            let alternates = directory.join("objects/info/alternates");
            if alternates.try_exists()? {
                return Err(odd(&alternates).into());
            }
            let entries = match fs::read_dir(&directory) {
                Err(error) if error.kind() == ErrorKind::NotFound => continue,
                entries => entries?,
            };
            for entry in entries {
                let entry = entry?;
                let (path, kind) = (entry.path(), entry.file_type()?);
                if kind.is_symlink() && !path.is_file() {
                    return Err(odd(&path).into());
                }
                if kind.is_dir() {
                    waiting.push(path);
                }
            }
        }
        Ok(())
    }

    async fn reached(
        &self,
        candidates: &Candidates,
        aside: Option<&Path>,
    ) -> Result<BTreeSet<PackName>, PacksError> {
        let mut git = self.walk(aside);
        git.args(WALK);
        let tell = async |stdin: &mut ChildStdin| {
            for start in 0..=u8::MAX {
                let start = format!("{start:02x}");
                let lines = loose_ids(&self.objects, &start)?;
                stdin.write_all(lines.as_bytes()).await?;
            }
            for index in files_in(&self.objects.join("pack"), "idx")? {
                let name = PackName::of_file(&index);
                let is_a_candidate = name.is_some_and(|name| candidates.contains_key(&name));
                let has_no_pack = !index.with_extension("pack").exists() && index.exists();
                if is_a_candidate || has_no_pack {
                    continue;
                }
                for some in ids_in_file(&index).await?.0.chunks(IDS_AT_ONCE) {
                    let lines: String = some.iter().map(line_of).collect();
                    stdin.write_all(lines.as_bytes()).await?;
                }
            }
            Ok(())
        };
        let hear = async |stdout| {
            let mut needed = BTreeSet::new();
            let (mut stdout, mut line) = (BufReader::new(stdout), Vec::new());
            while stdout.read_until(b'\n', &mut line).await? > 0 {
                add_holders(&mut needed, candidates, line.trim_ascii_end());
                line.clear();
            }
            Ok(needed)
        };
        Ok(converse(git, tell, hear).await?)
    }

    fn walk(&self, aside: Option<&Path>) -> process::Command {
        let mut git = safe_git(self.checkout);
        git.env("GIT_GRAFT_FILE", "/dev/null");
        if let Some(aside) = aside {
            git.env("GIT_OBJECT_DIRECTORY", aside);
        }
        git
    }
}

struct Aside {
    objects: PathBuf,
    path: PathBuf,
    is_over: bool,
    _lock: File,
}

impl Aside {
    fn take<'a>(objects: &Path, names: impl Iterator<Item = &'a PackName>) -> io::Result<Self> {
        let path = objects.join(new_name(ASIDE)?);
        fs::create_dir(&path)?;
        let lock = File::create(path.join(LOCK))?;
        lock.try_lock()?;
        let aside = Self {
            objects: objects.into(),
            path,
            is_over: false,
            _lock: lock,
        };
        fs::create_dir(aside.path.join("info"))?;
        fs::write(aside.path.join("info/alternates"), "..\n")?;
        fs::create_dir(aside.path.join("pack"))?;
        for name in names {
            for extension in OF_A_PACK.iter().rev() {
                let file = Path::new("pack").join(name.file(extension));
                match fs::rename(objects.join(&file), aside.path.join(&file)) {
                    Err(error) if error.kind() == ErrorKind::NotFound && *extension == "rev" => {}
                    moved => moved?,
                }
            }
        }
        Ok(aside)
    }

    fn delete(mut self) -> io::Result<()> {
        let deleted = self.objects.join(new_name(QUARANTINE)?);
        fs::rename(&self.path, &deleted)?;
        self.is_over = true;
        let emptied = fs::remove_dir_all(deleted.join("pack"));
        if let Err(error) = emptied.and_then(|()| fs::remove_dir_all(&deleted)) {
            let path = deleted.display();
            tracing::warn!(%path, %error, "could not delete all of some packs yet");
        }
        Ok(())
    }
}

impl Drop for Aside {
    fn drop(&mut self) {
        if !self.is_over
            && let Err(error) = put_back(&self.objects, &self.path)
        {
            let path = self.path.display();
            tracing::error!(%path, %error, "could not put back packs that may be needed");
        }
    }
}

pub fn put_back_what_is_aside(objects: &Path) -> io::Result<()> {
    for entry in fs::read_dir(objects)? {
        let entry = entry?;
        if !entry.file_type()?.is_dir() || !is_named(&entry.file_name().to_string_lossy(), ASIDE) {
            continue;
        }
        let path = entry.path();
        let lock = File::create(path.join(LOCK))?;
        match lock.try_lock() {
            Ok(()) => put_back(objects, &path)?,
            Err(TryLockError::WouldBlock) => {}
            Err(TryLockError::Error(error)) => return Err(error),
        }
    }
    Ok(())
}

fn put_back(objects: &Path, aside: &Path) -> io::Result<()> {
    for extension in OF_A_PACK {
        for file in files_in(&aside.join("pack"), extension)? {
            let name = file.file_name().unwrap_or_default();
            let place = objects.join("pack").join(name);
            if !place.exists() {
                fs::rename(&file, place)?;
            } else if place.metadata()?.len() == file.metadata()?.len() {
                fs::remove_file(&file)?;
            } else {
                let other = format!("another file is at {}", place.display());
                return Err(io::Error::other(other));
            }
        }
    }
    fs::remove_dir_all(aside)
}

impl Ids {
    pub fn lines(&self) -> String {
        self.0.iter().map(line_of).collect()
    }

    fn hold(&self, digits: &[u8]) -> bool {
        let mut least = [0; ID_BYTES];
        if digits.len() > 2 * ID_BYTES {
            return false;
        }
        for (byte, pair) in least.iter_mut().zip(digits.chunks(2)) {
            let mut pair = pair.iter().map(|&digit| value_of(digit));
            *byte = pair.next().unwrap_or_default() << 4 | pair.next().unwrap_or_default();
        }
        let at = self.0.partition_point(|id| *id < least);
        let found = self.0.get(at);
        found.is_some_and(|id| starts_with_digits(id, digits))
    }
}

fn value_of(digit: u8) -> u8 {
    let value = char::from(digit).to_digit(16);
    value
        .and_then(|value| u8::try_from(value).ok())
        .unwrap_or_default()
}

fn starts_with_digits(bytes: &[u8], digits: &[u8]) -> bool {
    let halves = bytes.iter().flat_map(|byte| [byte >> 4, byte & 0xf]);
    digits.len() <= 2 * bytes.len()
        && halves
            .zip(digits)
            .all(|(half, &digit)| char::from(digit).to_digit(16) == Some(u32::from(half)))
}

fn line_of(id: &[u8; ID_BYTES]) -> String {
    let halves = id.iter().flat_map(|byte| [byte >> 4, byte & 0xf]);
    halves
        .filter_map(|half| char::from_digit(half.into(), 16))
        .chain(['\n'])
        .collect()
}

fn loose_ids(objects: &Path, start: &str) -> io::Result<String> {
    let entries = match fs::read_dir(objects.join(start)) {
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(String::new()),
        entries => entries?,
    };
    let mut lines = String::new();
    for entry in entries {
        let id = format!("{start}{}", entry?.file_name().to_string_lossy());
        if id.parse::<CommitId>().is_ok() {
            lines.extend([&id, "\n"]);
        }
    }
    Ok(lines)
}

async fn ids_of_pack(packs: &Path, name: &PackName) -> Result<Ids, GitError> {
    let (pack, index) = (packs.join(name.file("pack")), packs.join(name.file("idx")));
    let bytes = read(&index).await?.ok_or_else(|| odd(&index))?;
    let checksums = bytes.len().checked_sub(2 * ID_BYTES);
    let of_its_pack = checksums.and_then(|at| bytes.get(at..at + ID_BYTES));
    if !of_its_pack.is_some_and(|checksum| name.is_the_checksum(checksum)) {
        return Err(odd(&index));
    }
    let mut checksum = [0; ID_BYTES];
    let mut file = File::open(&pack)?;
    file.seek(SeekFrom::End(-20))?;
    file.read_exact(&mut checksum)?;
    if !name.is_the_checksum(&checksum) {
        return Err(odd(&pack));
    }
    ids_in(&bytes).ok_or_else(|| odd(&index))
}

pub async fn renew(objects: &Path, mut ids: Vec<&str>) -> Result<(), GitError> {
    let mut indexes = files_in(&objects.join("pack"), "idx")?;
    let holds_unreachable = |index: &Path| index.with_extension("mtimes").exists();
    indexes.sort_by_cached_key(|index| {
        let size = index.metadata().map_or(0, |index| index.len());
        (holds_unreachable(index), Reverse(size))
    });
    for index in indexes {
        let pack = index.with_extension("pack");
        if ids.is_empty() {
            return Ok(());
        }
        if !pack.exists() {
            continue;
        }
        let in_pack = ids_in_file(&index).await?;
        let before = ids.len();
        ids.retain(|id| !in_pack.hold(id.as_bytes()));
        if ids.len() == before {
            continue;
        }
        if holds_unreachable(&index) {
            let odd = "git may soon delete an object that was fetched again";
            return Err(GitError::Failed(odd.into()));
        }
        renew_file(&pack)?;
        index.metadata()?;
    }
    for id in ids {
        let (start, rest) = id.split_at_checked(2).ok_or_else(|| odd(objects))?;
        renew_file(&objects.join(start).join(rest))?;
        yield_now().await;
    }
    Ok(())
}

fn renew_file(path: &Path) -> io::Result<()> {
    let now = Timespec {
        tv_sec: 0,
        tv_nsec: UTIME_NOW,
    };
    let times = Timestamps {
        last_access: now,
        last_modification: now,
    };
    utimensat(CWD, path, &times, AtFlags::empty())?;
    path.metadata()?;
    Ok(())
}

pub async fn ids_in_file(index: &Path) -> Result<Ids, GitError> {
    let ids = read(index).await?.and_then(|bytes| ids_in(&bytes));
    ids.ok_or_else(|| odd(index))
}

fn ids_in(index: &[u8]) -> Option<Ids> {
    if !index.starts_with(&INDEX_START) {
        return ids_in_version_1(index);
    }
    let count = number(index.get(COUNT_AT..IDS_AT)?)?;
    let end = count.checked_mul(ID_BYTES)?.checked_add(IDS_AT)?;
    let (ids, _) = index.get(IDS_AT..end)?.as_chunks();
    ids.is_sorted().then(|| Ids(ids.to_vec()))
}

fn ids_in_version_1(index: &[u8]) -> Option<Ids> {
    let starts_at = COUNT_IN_VERSION_1_AT + 4;
    let count = number(index.get(COUNT_IN_VERSION_1_AT..starts_at)?)?;
    let end = count.checked_mul(4 + ID_BYTES)?.checked_add(starts_at)?;
    let (entries, _) = index.get(starts_at..end)?.as_chunks::<{ 4 + ID_BYTES }>();
    let ids = entries
        .iter()
        .filter_map(|entry| entry.last_chunk().copied());
    let ids: Vec<_> = ids.collect();
    let is_whole = index.len() == end + 2 * ID_BYTES && ids.is_sorted();
    is_whole.then_some(Ids(ids))
}

fn chunk<'a>(file: &'a [u8], kind: &[u8], table_at: usize, wanted: &[u8]) -> Option<&'a [u8]> {
    if !file.starts_with(kind) {
        return None;
    }
    let (entries, _) = file.get(table_at..)?.as_chunks::<12>();
    let mut entries = entries.iter().map(|entry| entry.split_at(4));
    let (_, start) = entries.find(|(id, _)| *id == wanted)?;
    let (_, end) = entries.next()?;
    file.get(number(start)?..number(end)?)
}

fn number(bytes: &[u8]) -> Option<usize> {
    bytes.iter().try_fold(0_usize, |number, &byte| {
        number.checked_mul(256)?.checked_add(byte.into())
    })
}

fn extensions_of(packs: &Path, name: &PackName) -> io::Result<BTreeSet<String>> {
    let start = name.file("");
    let mut extensions = BTreeSet::new();
    for entry in fs::read_dir(packs)? {
        let file = entry?.file_name();
        extensions.extend(file.to_string_lossy().strip_prefix(&start).map(Into::into));
    }
    Ok(extensions)
}

pub fn files_in(directory: &Path, extension: &str) -> io::Result<Vec<PathBuf>> {
    let entries = match fs::read_dir(directory) {
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
        entries => entries?,
    };
    let mut files = entries
        .map(|entry| Ok(entry?.path()))
        .collect::<io::Result<Vec<_>>>()?;
    files.retain(|file| file.extension() == Some(OsStr::new(extension)));
    Ok(files)
}

async fn read(path: &Path) -> io::Result<Option<Vec<u8>>> {
    let path = path.to_owned();
    match spawn_blocking(move || fs::read(path)).await? {
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(None),
        bytes => bytes.map(Some),
    }
}

pub fn modified_at(path: &Path) -> io::Result<Timestamp> {
    let modified_at = path.metadata()?.modified()?;
    Timestamp::try_from(modified_at).map_err(io::Error::other)
}

fn odd(path: &Path) -> GitError {
    GitError::Failed(format!("{} is not as expected", path.display()))
}

#[cfg(test)]
pub mod tests;
