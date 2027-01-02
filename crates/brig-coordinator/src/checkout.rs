use std::collections::BTreeSet;
use std::ffi::OsStr;
use std::fmt;
use std::fs;
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::process::{self, Output, Stdio};

use brig_domain::GitHubRepository;
use tokio::process::Command;
use tokio::task::spawn_blocking;

const MOST_NAMED: usize = 3;
const MOST_CHARACTERS_NAMED: usize = 100;
const LONGEST_GITHUB_LOGIN: usize = 39;
const TOKEN_STARTS: [&str; 7] = [
    "ghp_",
    "gho_",
    "ghu_",
    "ghs_",
    "ghr_",
    "github_pat_",
    "glpat-",
];
const VARIABLES_THAT_POINT_GIT_ELSEWHERE: [&str; 14] = [
    "GIT_ALTERNATE_OBJECT_DIRECTORIES",
    "GIT_COMMON_DIR",
    "GIT_CONFIG",
    "GIT_CONFIG_COUNT",
    "GIT_CONFIG_PARAMETERS",
    "GIT_DIR",
    "GIT_GRAFT_FILE",
    "GIT_IMPLICIT_WORK_TREE",
    "GIT_INDEX_FILE",
    "GIT_NAMESPACE",
    "GIT_OBJECT_DIRECTORY",
    "GIT_PREFIX",
    "GIT_SHALLOW_FILE",
    "GIT_WORK_TREE",
];

/// Why no Sandbox may be made from a checkout.
#[derive(Debug, thiserror::Error)]
pub enum CheckoutError {
    /// The path leads nowhere.
    #[error("could not find the checkout {}: {reason}", path.display())]
    NotFound {
        /// The path.
        path: PathBuf,
        /// What the attempt ended in.
        reason: io::Error,
    },
    /// The path cannot be kept as text.
    #[error("the path {} is not UTF-8", .0.display())]
    NotUtf8(PathBuf),
    /// Git could not be started.
    #[error("could not run git: {0}")]
    NoGit(io::Error),
    /// The directory is in no checkout, or git would not read it.
    #[error("the directory is not a git checkout: {0}")]
    NotACheckout(String),
    /// The directory is inside a checkout.
    #[error("the directory is not the top of its checkout, which is {}", .0.display())]
    NotTheTop(PathBuf),
    /// The checkout is a worktree that `git worktree add` made.
    #[error("the checkout is a secondary worktree of {}: use the main one", .0.display())]
    SecondaryWorktree(PathBuf),
    /// An address of `origin` has a password or a token in it.
    #[error(
        "the address of `origin` has a password or a token in it, which a Worker could read: give \
         `origin` an address without one"
    )]
    SecretInOrigin,
    /// The checkout holds what a new clone would not.
    #[error("the checkout is not clean: {0}")]
    NotClean(Dirt),
    /// A directory in the checkout could not be read.
    #[error("could not look through the checkout: {0}")]
    Unreadable(io::Error),
    /// Git failed on the checkout.
    #[error("git could not read the checkout: {0}")]
    GitFailed(String),
}

/// The files of a checkout that a new clone would not have.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Dirt {
    modified: Vec<String>,
    untracked: Vec<String>,
    ignored: Vec<String>,
    hidden: Vec<String>,
}

impl fmt::Display for Dirt {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut separator = "";
        for (kind, files) in [
            ("modified", &self.modified),
            ("untracked", &self.untracked),
            ("ignored", &self.ignored),
            ("assume-unchanged or skip-worktree", &self.hidden),
        ] {
            if files.is_empty() {
                continue;
            }
            let named: Vec<_> = files
                .iter()
                .take(MOST_NAMED)
                .map(|file| cut(file))
                .collect();
            write!(formatter, "{separator}{kind}: {}", named.join(", "))?;
            if let Some(more @ 1..) = files.len().checked_sub(MOST_NAMED) {
                write!(formatter, " and {more} more")?;
            }
            separator = "; ";
        }
        Ok(())
    }
}

fn cut(file: &str) -> String {
    let mut characters = file.escape_debug();
    let kept: String = characters.by_ref().take(MOST_CHARACTERS_NAMED).collect();
    if characters.next().is_some() {
        kept + "…"
    } else {
        kept
    }
}

#[derive(Debug, PartialEq, Eq)]
pub struct Checkout {
    pub path: String,
    pub github: Option<GitHubRepository>,
}

pub async fn check(path: &Path) -> Result<Checkout, CheckoutError> {
    let top = fs::canonicalize(path).map_err(|reason| CheckoutError::NotFound {
        path: path.into(),
        reason,
    })?;
    refuse_if_not_a_main_checkout(&top).await?;
    let dirt = dirt_in(&top).await?;
    if dirt != Dirt::default() {
        return Err(CheckoutError::NotClean(dirt));
    }
    let origin = git(&top, &["ls-remote", "--get-url", "origin"]).await?;
    let origin = String::from_utf8_lossy(&origin);
    let origin = origin.trim_end();
    if holds_a_secret(origin) || has_a_secret_configured(&top).await? {
        return Err(CheckoutError::SecretInOrigin);
    }
    let github = GitHubRepository::from_remote(origin);
    let path = top
        .into_os_string()
        .into_string()
        .map_err(|path| CheckoutError::NotUtf8(path.into()))?;
    Ok(Checkout { path, github })
}

async fn has_a_secret_configured(top: &Path) -> Result<bool, CheckoutError> {
    let addresses = [
        "config",
        "--null",
        "--get-regexp",
        r"^remote\.origin\.(push)?url$",
    ];
    let output = run_git(top, &addresses).await?;
    let has_none = output.status.code() == Some(1);
    if !output.status.success() && !has_none {
        return Err(CheckoutError::GitFailed(complaint(&output)));
    }
    Ok(entries(&output.stdout).any(|entry| {
        let entry = String::from_utf8_lossy(entry);
        entry
            .split_once('\n')
            .is_some_and(|(_, address)| holds_a_secret(address))
    }))
}

fn holds_a_secret(address: &str) -> bool {
    let Some((_, rest)) = address.split_once("://") else {
        return false;
    };
    let authority = rest.split('/').next().unwrap_or_default();
    let Some((user, _)) = authority.rsplit_once('@') else {
        return false;
    };
    user.contains(':')
        || user.len() > LONGEST_GITHUB_LOGIN
        || TOKEN_STARTS.iter().any(|start| user.starts_with(start))
}

async fn refuse_if_not_a_main_checkout(top: &Path) -> Result<(), CheckoutError> {
    let question = [
        "rev-parse",
        "--path-format=absolute",
        "--show-toplevel",
        "--git-dir",
        "--git-common-dir",
    ];
    let output = run_git(top, &question).await?;
    if !output.status.success() {
        return Err(CheckoutError::NotACheckout(complaint(&output)));
    }
    let mut lines = output.stdout.split(|&byte| byte == b'\n').map(path_of);
    let (Some(its_top), Some(git_directory), Some(common_directory)) =
        (lines.next(), lines.next(), lines.next())
    else {
        return Err(CheckoutError::GitFailed("it named no directories".into()));
    };
    if its_top != top {
        return Err(CheckoutError::NotTheTop(its_top.into()));
    }
    if git_directory != common_directory {
        return Err(CheckoutError::SecondaryWorktree(common_directory.into()));
    }
    Ok(())
}

async fn dirt_in(top: &Path) -> Result<Dirt, CheckoutError> {
    let mut dirt = Dirt::default();
    let mut submodules = BTreeSet::new();
    let mut waiting = vec![PathBuf::new()];
    while let Some(inside) = waiting.pop() {
        let directory = top.join(&inside);
        let named = |file: &Path| inside.join(file).to_string_lossy().into_owned();
        let status = [
            "status",
            "--porcelain=v1",
            "-z",
            "--no-renames",
            "--untracked-files=normal",
            "--ignored=traditional",
            "--ignore-submodules=dirty",
        ];
        for entry in entries(&git(&directory, &status).await?) {
            let (kind, file) = entry.split_at_checked(3).unwrap_or((b"", entry));
            let file = named(path_of(file));
            match kind {
                b"?? " => dirt.untracked.push(file),
                b"!! " => dirt.ignored.push(file),
                _ => dirt.modified.push(file),
            }
        }
        let listing = git(&directory, &["ls-files", "-v", "--stage", "-z"]).await?;
        for entry in entries(&listing) {
            let mut parts = entry.splitn(2, |&byte| byte == b'\t');
            let (Some(about), Some(file)) = (parts.next(), parts.next()) else {
                return Err(CheckoutError::GitFailed("its list of files is odd".into()));
            };
            let file = path_of(file);
            let on_disk = directory.join(file);
            let is_hidden = about
                .first()
                .is_some_and(|tag| *tag == b'S' || tag.is_ascii_lowercase());
            if is_hidden && on_disk.symlink_metadata().is_ok() {
                dirt.hidden.push(named(file));
            }
            if about.split(|&byte| byte == b' ').nth(1) != Some(b"160000") {
                continue;
            }
            if is_a_checkout(&on_disk).await? {
                submodules.insert(on_disk);
                waiting.push(inside.join(file));
            } else if holds_something(&on_disk) {
                dirt.untracked.push(named(file));
            }
        }
    }
    if dirt == Dirt::default() {
        let searched = top.to_owned();
        let found = spawn_blocking(move || stray_git_directories(&searched, &submodules)).await;
        dirt.untracked = found
            .map_err(io::Error::other)
            .flatten()
            .map_err(CheckoutError::Unreadable)?;
    }
    Ok(dirt)
}

fn stray_git_directories(top: &Path, submodules: &BTreeSet<PathBuf>) -> io::Result<Vec<String>> {
    let mut found = Vec::new();
    let mut waiting = vec![top.to_owned()];
    while let Some(directory) = waiting.pop() {
        let has_its_own = directory == top || submodules.contains(&directory);
        for entry in fs::read_dir(&directory)? {
            let entry = entry?;
            if entry.file_name().eq_ignore_ascii_case(".git") {
                if !has_its_own {
                    let path = entry.path();
                    let inside = path.strip_prefix(top).unwrap_or(&path);
                    found.push(inside.to_string_lossy().into_owned());
                }
            } else if entry.file_type()?.is_dir() {
                waiting.push(entry.path());
            }
        }
    }
    found.sort();
    Ok(found)
}

async fn is_a_checkout(directory: &Path) -> Result<bool, CheckoutError> {
    if !directory.join(".git").exists() {
        return Ok(false);
    }
    let output = run_git(directory, &["rev-parse", "--show-toplevel"]).await?;
    let its_top = output.stdout.strip_suffix(b"\n").unwrap_or_default();
    Ok(output.status.success() && path_of(its_top) == directory)
}

fn holds_something(directory: &Path) -> bool {
    fs::read_dir(directory).is_ok_and(|mut entries| entries.next().is_some())
}

pub fn entries(answer: &[u8]) -> impl Iterator<Item = &[u8]> {
    answer
        .split(|&byte| byte == 0)
        .filter(|entry| !entry.is_empty())
}

pub fn path_of(bytes: &[u8]) -> &Path {
    Path::new(OsStr::from_bytes(bytes))
}

async fn git(directory: &Path, arguments: &[&str]) -> Result<Vec<u8>, CheckoutError> {
    let output = run_git(directory, arguments).await?;
    if output.status.success() {
        Ok(output.stdout)
    } else {
        Err(CheckoutError::GitFailed(complaint(&output)))
    }
}

/// A `git` that works on the checkout at a directory, whatever the environment says, and starts no
/// maintenance there. The arguments that say what to do are still to be added.
#[must_use]
pub fn git_in(directory: &Path) -> process::Command {
    let mut command = process::Command::new("git");
    for variable in VARIABLES_THAT_POINT_GIT_ELSEWHERE {
        command.env_remove(variable);
    }
    command
        .args(["--no-optional-locks", "-c", "core.fsmonitor=false"])
        .args(["-c", "maintenance.auto=false", "-C"])
        .arg(directory);
    command
}

async fn run_git(directory: &Path, arguments: &[&str]) -> Result<Output, CheckoutError> {
    Command::from(git_in(directory))
        .args(arguments)
        .stdin(Stdio::null())
        .kill_on_drop(true)
        .output()
        .await
        .map_err(CheckoutError::NoGit)
}

fn complaint(output: &Output) -> String {
    let said = String::from_utf8_lossy(&output.stderr);
    match said.lines().find(|line| !line.trim().is_empty()) {
        Some(line) => cut_line(line),
        None => output.status.to_string(),
    }
}

fn cut_line(line: &str) -> String {
    line.chars().take(1_000).collect()
}

#[cfg(test)]
mod tests {
    use std::process::Command;

    use tempfile::TempDir;

    use super::*;

    fn git(directory: &Path, arguments: &[&str]) {
        let status = Command::new("git")
            .current_dir(directory)
            .args(["-c", "user.name=Ada", "-c", "user.email=ada@example.com"])
            .args(["-c", "protocol.file.allow=always"])
            .args(["-c", "maintenance.auto=false"])
            .args(arguments)
            .status();
        assert!(status.unwrap().success(), "{arguments:?}");
    }

    fn commit_all(directory: &Path) {
        git(directory, &["add", "."]);
        git(directory, &["commit", "--quiet", "--message", "Change"]);
    }

    fn write(directory: &Path, files: &[&str]) {
        for file in files {
            let file = directory.join(file);
            fs::create_dir_all(file.parent().unwrap()).unwrap();
            fs::write(file, "text\n").unwrap();
        }
    }

    fn new_checkout() -> (TempDir, PathBuf) {
        let directory = tempfile::tempdir().unwrap();
        let top = directory.path().canonicalize().unwrap().join("main");
        make(&top);
        (directory, top)
    }

    fn make(top: &Path) {
        write(top, &["a", "b", "in/c"]);
        fs::write(top.join(".gitignore"), ".env\nbuilt/\n").unwrap();
        git(top, &["init", "--quiet"]);
        commit_all(top);
    }

    async fn dirt(top: &Path) -> String {
        match check(top).await {
            Err(CheckoutError::NotClean(dirt)) => dirt.to_string(),
            other => panic!("{other:?}"),
        }
    }

    #[tokio::test]
    async fn a_clean_checkout_passes_whatever_its_origin_is() {
        let (_directory, top) = new_checkout();
        let path = top.to_str().unwrap().to_owned();
        let github = None;
        assert_eq!(check(&top).await.unwrap(), Checkout { path, github });
        for (origin, github) in [
            ("../elsewhere", None),
            ("https://github.com/ada/site.git", Some("ada/site")),
            ("short:ada/site", Some("ada/site")),
        ] {
            git(&top, &["config", "remote.origin.url", origin]);
            let base = "url.git@github.com:.insteadOf";
            git(&top, &["config", base, "short:"]);
            let found = check(&top).await.unwrap().github;
            let found = found.map(|github| github.to_string());
            assert_eq!(found.as_deref(), github, "{origin}");
        }
    }

    #[tokio::test]
    async fn an_origin_with_a_secret_in_it_is_refused_without_naming_it() {
        let (_directory, top) = new_checkout();
        let long = format!("https://{}@github.com/ada/site", "a1".repeat(20));
        for secret in [
            "https://ada:hunter2@github.com/ada/site.git",
            "https://ghp_hunter2@github.com/ada/site.git",
            "https://git:hunter2@git.example.com/ada/site.git",
            "https://glpat-hunter2@gitlab.com/ada/site.git",
            &long,
        ] {
            for (key, value) in [
                ("remote.origin.url", secret),
                ("remote.origin.pushurl", secret),
                ("url.PLACE.insteadOf", "https://github.com/ada/site"),
            ] {
                let plain = "https://github.com/ada/site";
                git(&top, &["config", "remote.origin.url", plain]);
                check(&top).await.unwrap();
                let key = key.replace("PLACE", secret);
                git(&top, &["config", &key, value]);
                let refused = check(&top).await.unwrap_err();
                assert!(matches!(refused, CheckoutError::SecretInOrigin), "{key}");
                assert!(!refused.to_string().contains("hunter2"));
                git(&top, &["config", "--unset", &key]);
            }
        }
        for plain in [
            "https://ada@github.com/ada/site.git",
            "ssh://git@ssh.github.com:443/ada/site.git",
            "git@github.com:ada/site.git",
            "https://git.example.com:8443/ada/me@home:site",
        ] {
            assert!(!holds_a_secret(plain), "{plain}");
        }
    }

    #[tokio::test]
    async fn everything_a_new_clone_would_not_have_is_named_by_its_kind() {
        let (_directory, top) = new_checkout();
        write(&top, &["new", "in/new", ".env", "in/built/x", "in/built/y"]);
        fs::write(top.join("a"), "changed").unwrap();
        fs::remove_file(top.join("b")).unwrap();
        git(&top, &["mv", "in/c", "in/d"]);
        assert_eq!(
            dirt(&top).await,
            "modified: a, b, in/c and 1 more; untracked: in/new, new; ignored: .env, in/built/"
        );
    }

    #[tokio::test]
    async fn a_file_git_status_was_told_to_leave_out_is_found() {
        let (_directory, top) = new_checkout();
        git(&top, &["update-index", "--assume-unchanged", "a"]);
        git(&top, &["update-index", "--skip-worktree", "b", "in/c"]);
        fs::remove_file(top.join("in/c")).unwrap();
        git(&top, &["config", "status.showUntrackedFiles", "no"]);
        write(&top, &["new"]);
        assert_eq!(
            dirt(&top).await,
            "untracked: new; assume-unchanged or skip-worktree: a, b"
        );
    }

    #[tokio::test]
    async fn a_submodule_is_checked_like_the_checkout_around_it() {
        let (directory, top) = new_checkout();
        make(&directory.path().join("library"));
        for name in ["one", "two"] {
            git(&top, &["submodule", "--quiet", "add", "../library", name]);
        }
        commit_all(&top);
        check(&top).await.unwrap();
        write(&top, &["one/.env", "one/new"]);
        git(&top, &["submodule", "--quiet", "deinit", "two"]);
        check_is_hidden_from_git_status(&top);
        write(&top, &["two/new"]);
        assert_eq!(
            dirt(&top).await,
            "untracked: two, one/new; ignored: one/.env"
        );
    }

    fn check_is_hidden_from_git_status(top: &Path) {
        let status = Command::new("git")
            .current_dir(top)
            .args(["status", "--porcelain", "--ignored"])
            .output();
        let status = String::from_utf8(status.unwrap().stdout).unwrap();
        assert!(!status.contains(".env"), "{status}");
    }

    #[tokio::test]
    async fn a_submodule_whose_git_directory_is_broken_is_dirt() {
        let (directory, top) = new_checkout();
        make(&directory.path().join("library"));
        git(&top, &["submodule", "--quiet", "add", "../library", "one"]);
        commit_all(&top);
        fs::remove_file(top.join("one/.git")).unwrap();
        fs::create_dir(top.join("one/.git")).unwrap();
        assert_eq!(dirt(&top).await, "untracked: one");
    }

    #[tokio::test]
    async fn a_git_directory_below_the_top_is_dirt() {
        let (_directory, top) = new_checkout();
        git(&top.join("in"), &["init", "--quiet"]);
        assert_eq!(dirt(&top).await, "untracked: in/.git");
    }

    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn a_name_that_is_not_utf_8_hides_nothing() {
        let (directory, top) = new_checkout();
        make(&directory.path().join("library"));
        let name = path_of(b"odd\xff");
        git(&top, &["submodule", "--quiet", "add", "../library", "one"]);
        fs::write(top.join(name), "text").unwrap();
        commit_all(&top);
        check(&top).await.unwrap();
        let listed = Command::new("git")
            .current_dir(&top)
            .args(["update-index", "--assume-unchanged"])
            .arg(name)
            .status();
        assert!(listed.unwrap().success());
        let expected = "assume-unchanged or skip-worktree: odd\u{fffd}";
        assert_eq!(dirt(&top).await, expected);
    }

    #[tokio::test]
    async fn only_the_top_of_a_main_checkout_is_taken() {
        let (directory, top) = new_checkout();
        let refused = check(&top.join("in")).await;
        assert!(matches!(refused, Err(CheckoutError::NotTheTop(found)) if found == top));
        git(&top, &["worktree", "add", "--quiet", "../second"]);
        let refused = check(&directory.path().join("second")).await;
        assert!(matches!(refused, Err(CheckoutError::SecondaryWorktree(_))));
        for inside in [top.join(".git"), directory.path().into()] {
            let refused = check(&inside).await;
            assert!(matches!(refused, Err(CheckoutError::NotACheckout(_))));
        }
        let refused = check(&top.join("a")).await;
        assert!(matches!(refused, Err(CheckoutError::NotACheckout(_))));
    }

    #[test]
    fn a_long_or_odd_file_name_is_cut_and_escaped() {
        let dirt = Dirt {
            untracked: vec!["a\nb".into(), "é".repeat(MOST_CHARACTERS_NAMED + 1)],
            ..Default::default()
        };
        let cut = "é".repeat(MOST_CHARACTERS_NAMED);
        assert_eq!(dirt.to_string(), format!("untracked: a\\nb, {cut}…"));
    }
}
