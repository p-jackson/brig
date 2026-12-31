use std::collections::HashSet;
use std::ffi::OsStr;
use std::fs::{self, File};
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use anyhow::{Context, Result, bail};

use crate::sandbox::{delete, entries, is_directory, let_owner_change};

const DEFAULT_BRANCH: &str = "refs/remotes/origin/HEAD";
const SETTINGS: [&str; 5] = [
    "advice.detachedHead=false",
    "core.fsmonitor=false",
    "core.hooksPath=/dev/null",
    "maintenance.auto=false",
    "submodule.recurse=false",
];
const VARIABLES_THAT_POINT_GIT_ELSEWHERE: [&str; 6] = [
    "GIT_COMMON_DIR",
    "GIT_DIR",
    "GIT_INDEX_FILE",
    "GIT_NAMESPACE",
    "GIT_OBJECT_DIRECTORY",
    "GIT_WORK_TREE",
];
const OF_THE_LAST_TASK: [&str; 9] = [
    "gh-stack",
    "gh-stack.lock",
    "gh-stack-operation.lock",
    "index",
    "info/sparse-checkout",
    "rebase-apply",
    "rebase-merge",
    "sequencer",
    "worktrees",
];
const SUBMODULE: &[u8] = b"160000 ";

pub fn head_of(clone: &Path) -> Result<String> {
    let question = ["rev-parse", "--verify", "HEAD^{commit}"];
    text(git_with(clone, Stdio::null(), &question)?)
}

pub struct Clone<'a> {
    top: PathBuf,
    git_directory: PathBuf,
    lock: &'a File,
}

struct Submodule {
    directory: PathBuf,
    commit: String,
}

impl<'a> Clone<'a> {
    pub fn at(directory: &Path, lock: &'a File) -> Result<Self> {
        let ask = |what| {
            let question = ["rev-parse", "--path-format=absolute", what];
            text(git(directory, lock, &question)?)
        };
        Ok(Self {
            top: ask("--show-toplevel")?.into(),
            git_directory: ask("--git-common-dir")?.into(),
            lock,
        })
    }

    pub fn reset(&self) -> Result<String> {
        self.delete_locks()?;
        self.git(&[
            "fetch",
            "--quiet",
            "--prune",
            "--no-recurse-submodules",
            "origin",
            "+refs/heads/*:refs/remotes/origin/*",
            "+refs/tags/*:refs/tags/*",
        ])?;
        self.git(&["remote", "set-head", "origin", "--auto"])?;
        self.start_from(DEFAULT_BRANCH)?;
        text(self.git(&["rev-parse", "--abbrev-ref", DEFAULT_BRANCH])?)
    }

    fn start_from(&self, commit: &str) -> Result<()> {
        for name in OF_THE_LAST_TASK {
            delete_naming_it(&self.git_directory.join(name))?;
        }
        self.git(&["read-tree", commit])?;
        let _some_differ = self.git(&["update-index", "-q", "--refresh"]);
        self.let_owner_change_what_is_not_ignored()?;
        self.git(&["checkout", "--quiet", "--force", "--detach", commit])?;
        for _with_and_then_without_ignore_files_of_the_last_task in 0..2 {
            self.let_owner_change_what_is_not_ignored()?;
            self.git(&["clean", "--quiet", "-d", "--force", "--force"])?;
        }
        self.reset_submodules()?;
        self.git(&["bisect", "reset", "HEAD"])?;
        self.git(&["stash", "clear"])?;
        self.delete_branches()
    }

    fn reset_submodules(&self) -> Result<()> {
        let mut in_use = HashSet::new();
        for Submodule { directory, commit } in self.submodules()? {
            if !is_directory(&directory)? || !directory.join(".git").exists() {
                continue;
            }
            let found = Self::at(&directory, self.lock).ok();
            let Some(submodule) = found.filter(|found| found.top == directory) else {
                delete_naming_it(&directory)?;
                fs::create_dir(&directory)
                    .with_context(|| format!("could not make {}", directory.display()))?;
                continue;
            };
            let recorded = format!("{commit}^{{commit}}");
            if submodule.git(&["cat-file", "-e", &recorded]).is_err() {
                submodule
                    .git(&[
                        "fetch",
                        "--quiet",
                        "--no-recurse-submodules",
                        "origin",
                        &commit,
                    ])
                    .with_context(|| {
                        format!("could not fetch the submodule {}", directory.display())
                    })?;
            }
            submodule.start_from(&recorded)?;
            in_use.insert(submodule.git_directory);
        }
        let mut waiting = vec![self.git_directory.join("modules")];
        while let Some(directory) = waiting.pop() {
            if in_use.contains(&directory) {
                continue;
            }
            if directory.join("HEAD").exists() {
                delete_naming_it(&directory)?;
            } else if is_directory(&directory)? {
                waiting.extend(entries(&directory)?);
            }
        }
        Ok(())
    }

    fn submodules(&self) -> Result<Vec<Submodule>> {
        let listed = self.git(&["ls-files", "--stage", "-z"])?;
        split(&listed, 0)
            .filter_map(|entry| entry.strip_prefix(SUBMODULE))
            .map(|entry| {
                let tab = entry.iter().position(|&byte| byte == b'\t');
                let (about, path) = tab
                    .and_then(|tab| Some((entry.get(..tab)?, entry.get(tab + 1..)?)))
                    .context("could not understand what `git ls-files` printed")?;
                let about = String::from_utf8_lossy(about);
                Ok(Submodule {
                    directory: self.top.join(OsStr::from_bytes(path)),
                    commit: about.split(' ').next().unwrap_or_default().into(),
                })
            })
            .collect()
    }

    fn let_owner_change_what_is_not_ignored(&self) -> Result<()> {
        let ignored = self.git(&[
            "ls-files",
            "--others",
            "--ignored",
            "--exclude-standard",
            "--directory",
            "-z",
        ])?;
        let mut left_alone: HashSet<_> = split(&ignored, 0)
            .map(|path| self.top.join(OsStr::from_bytes(path)))
            .collect();
        left_alone.extend(self.submodules()?.into_iter().map(|found| found.directory));
        left_alone.insert(self.top.join(".git"));
        let mut waiting = vec![self.top.clone()];
        while let Some(path) = waiting.pop() {
            if !left_alone.contains(&path) && is_directory(&path)? {
                let_owner_change(&path)
                    .with_context(|| format!("could not unlock {}", path.display()))?;
                waiting.extend(entries(&path)?);
            }
        }
        Ok(())
    }

    fn delete_branches(&self) -> Result<()> {
        let list = ["for-each-ref", "--format=%(refname:lstrip=2)", "refs/heads"];
        let listed = self.git(&list)?;
        let branches: Vec<_> = split(&listed, b'\n').map(OsStr::from_bytes).collect();
        if !branches.is_empty() {
            let delete = ["branch", "--quiet", "-D", "--"].map(OsStr::new);
            self.git(&[&delete[..], &branches].concat())?;
        }
        Ok(())
    }

    fn delete_locks(&self) -> Result<()> {
        let mut waiting = vec![self.git_directory.clone()];
        while let Some(directory) = waiting.pop() {
            for path in entries(&directory)? {
                if is_directory(&path)? {
                    waiting.push(path);
                } else if path.extension() == Some(OsStr::new("lock")) {
                    delete_naming_it(&path)?;
                }
            }
        }
        Ok(())
    }

    fn git(&self, arguments: &[impl AsRef<OsStr>]) -> Result<Vec<u8>> {
        git(&self.top, self.lock, arguments)
    }
}

fn split(listed: &[u8], end: u8) -> impl Iterator<Item = &[u8]> {
    listed
        .split(move |&byte| byte == end)
        .filter(|entry| !entry.is_empty())
}

fn delete_naming_it(path: &Path) -> Result<()> {
    delete(path).with_context(|| format!("could not delete {}", path.display()))
}

fn text(answer: Vec<u8>) -> Result<String> {
    let answer = String::from_utf8(answer).context("git printed what is not UTF-8")?;
    Ok(answer.trim_end().into())
}

fn git(directory: &Path, lock: &File, arguments: &[impl AsRef<OsStr>]) -> Result<Vec<u8>> {
    let lock_held_while_git_lives = Stdio::from(lock.try_clone()?);
    git_with(directory, lock_held_while_git_lives, arguments)
}

fn git_with(directory: &Path, stdin: Stdio, arguments: &[impl AsRef<OsStr>]) -> Result<Vec<u8>> {
    let mut command = Command::new("git");
    for variable in VARIABLES_THAT_POINT_GIT_ELSEWHERE {
        command.env_remove(variable);
    }
    for setting in SETTINGS {
        command.args(["-c", setting]);
    }
    let output = command
        .args(arguments)
        .current_dir(directory)
        .env("GIT_TERMINAL_PROMPT", "0")
        .stdin(stdin)
        .output()
        .with_context(|| format!("could not start `git` in {}", directory.display()))?;
    if !output.status.success() {
        let said = String::from_utf8_lossy(&output.stderr);
        let word = arguments.first().map_or_default(AsRef::as_ref);
        let word = word.display();
        bail!("`git {word}` ended with {}: {}", output.status, said.trim())
    }
    Ok(output.stdout)
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::PermissionsExt;

    use brig_testkit::fixture_checkout;
    use tempfile::TempDir;

    use super::*;

    struct Fixture {
        _directory: TempDir,
        origin: PathBuf,
        clone: PathBuf,
    }

    impl Fixture {
        fn new() -> Self {
            let directory = tempfile::tempdir().unwrap();
            let root = directory.path().canonicalize().unwrap();
            let (origin, clone) = (root.join("origin"), root.join("clone"));
            fixture_checkout(&origin, "nowhere").unwrap();
            let fixture = Self {
                _directory: directory,
                origin,
                clone,
            };
            fixture.clone_again();
            fixture
        }

        fn clone_again(&self) {
            delete(&self.clone).unwrap();
            let (from, to) = (self.origin.to_str().unwrap(), self.clone.to_str().unwrap());
            run(&self.origin, &["clone", "--quiet", from, to]);
        }

        fn with_a_submodule() -> (Self, PathBuf) {
            let fixture = Self::new();
            let library = fixture.origin.with_file_name("library");
            fixture_checkout(&library, "nowhere").unwrap();
            let add = ["submodule", "--quiet", "add", library.to_str().unwrap()];
            run(&fixture.origin, &[&add[..], &["sub"]].concat());
            run(&fixture.origin, &["commit", "--quiet", "--message", "Sub"]);
            fixture.clone_again();
            run(
                &fixture.clone,
                &["submodule", "--quiet", "update", "--init"],
            );
            let submodule = fixture.clone.join("sub");
            (fixture, submodule)
        }

        fn write(&self, name: &str, text: &str) {
            write(&self.clone, name, text);
        }

        fn is_like_origin(&self) {
            assert_eq!(reset(&self.clone).unwrap(), "origin/main");
            assert_eq!(said(&self.clone, &["status", "--porcelain"]), "");
            assert_eq!(
                said(&self.clone, &["rev-parse", "HEAD"]),
                said(&self.origin, &["rev-parse", "refs/heads/main"])
            );
            has_no_work_left(&self.clone);
        }
    }

    fn has_no_work_left(directory: &Path) {
        let left = ["for-each-ref", "refs/heads", "refs/stash", "refs/bisect"];
        assert_eq!(said(directory, &left), "");
        assert_eq!(said(directory, &["branch", "--show-current"]), "");
    }

    fn write(directory: &Path, name: &str, text: &str) {
        let path = directory.join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    fn commit(directory: &Path, name: &str, text: &str) {
        write(directory, name, text);
        run(directory, &["add", "--all"]);
        run(directory, &["commit", "--quiet", "--message", name]);
    }

    fn run(directory: &Path, arguments: &[&str]) {
        let allow = ["-c", "protocol.file.allow=always"];
        brig_testkit::git(directory, [&allow[..], arguments].concat()).unwrap();
    }

    fn said(directory: &Path, arguments: &[&str]) -> String {
        let lock = tempfile::tempfile().unwrap();
        text(git(directory, &lock, arguments).unwrap()).unwrap()
    }

    fn reset(clone: &Path) -> Result<String> {
        Clone::at(clone, &tempfile::tempfile()?)?.reset()
    }

    fn lock(path: &Path, mode: u32) {
        fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
    }

    #[test]
    fn work_of_every_kind_goes_and_ignored_files_stay() {
        let fixture = Fixture::new();
        let clone = &fixture.clone;
        run(clone, &["checkout", "--quiet", "-b", "ada/feature"]);
        run(clone, &["branch", "--track", "tracking", "origin/main"]);
        fixture.write("README.md", "stashed");
        run(clone, &["stash"]);
        commit(clone, "committed", "text");
        fixture.write("README.md", "edited");
        fixture.write("staged", "text");
        run(clone, &["add", "staged"]);
        run(clone, &["update-index", "--skip-worktree", "committed"]);
        fixture.write("drafts/notes.md", "untracked");
        fixture.write("drafts/.env", "ignored");
        fixture.write("target/debug/built", "ignored");
        fixture.write(".env", "ignored");
        run(clone, &["init", "--quiet", "nested"]);
        fixture.write("nested/file", "untracked");
        fixture.is_like_origin();
        for gone in ["committed", "staged", "drafts/notes.md", "nested"] {
            assert!(!clone.join(gone).exists(), "{gone}");
        }
        for kept in ["target/debug/built", ".env", "drafts/.env"] {
            assert_eq!(fs::read_to_string(clone.join(kept)).unwrap(), "ignored");
        }
        assert_eq!(
            fs::read_to_string(clone.join("README.md")).unwrap(),
            "A fixture\n"
        );
        let config = fs::read_to_string(clone.join(".git/config")).unwrap();
        assert!(!config.contains("[branch"), "{config}");
    }

    #[test]
    fn an_edit_that_git_was_told_to_leave_out_is_discarded() {
        let fixture = Fixture::new();
        for (flag, file) in [
            ("--skip-worktree", "README.md"),
            ("--assume-unchanged", ".gitignore"),
        ] {
            let before = fs::read_to_string(fixture.clone.join(file)).unwrap();
            run(&fixture.clone, &["update-index", flag, file]);
            fixture.write(file, "edited");
            fixture.is_like_origin();
            let after = fs::read_to_string(fixture.clone.join(file)).unwrap();
            assert_eq!(after, before);
            let flagged = said(&fixture.clone, &["ls-files", "-v"]);
            assert!(
                flagged.lines().all(|line| line.starts_with("H ")),
                "{flagged}"
            );
        }
    }

    #[test]
    fn a_sparse_checkout_does_not_come_back() {
        let fixture = Fixture::new();
        commit(&fixture.origin, "deep/file", "text");
        fixture.is_like_origin();
        for (how, only) in [("--cone", "target"), ("--no-cone", "/README.md")] {
            run(&fixture.clone, &["sparse-checkout", "set", how, only]);
            assert!(!fixture.clone.join("deep").exists());
            fixture.is_like_origin();
            run(&fixture.clone, &["checkout", "--quiet", "-b", "next"]);
            assert!(fixture.clone.join("deep/file").exists());
        }
    }

    #[test]
    fn an_ignored_file_that_was_added_by_force_stays() {
        let fixture = Fixture::new();
        let clone = &fixture.clone;
        for is_committed in [false, true] {
            fixture.write(".env", "ignored");
            run(clone, &["add", "--force", ".env"]);
            if is_committed {
                commit(clone, "committed", "text");
            }
            fixture.is_like_origin();
            assert_eq!(fs::read_to_string(clone.join(".env")).unwrap(), "ignored");
            assert!(!clone.join("committed").exists());
        }
    }

    #[test]
    fn a_file_that_did_not_change_is_not_written_again() {
        let fixture = Fixture::new();
        let modified = || {
            let file = fixture.clone.join("README.md");
            fs::metadata(file).unwrap().modified().unwrap()
        };
        let before = modified();
        run(&fixture.clone, &["checkout", "--quiet", "-b", "feature"]);
        commit(&fixture.clone, "committed", "text");
        fixture.is_like_origin();
        assert_eq!(modified(), before);
    }

    #[test]
    fn what_is_read_only_goes_unless_it_is_ignored() {
        let fixture = Fixture::new();
        let clone = &fixture.clone;
        commit(&fixture.origin, "tracked/file", "text");
        fixture.is_like_origin();
        fixture.write("tracked/file", "edited");
        fixture.write("cache/module/file", "untracked");
        fixture.write("cache/shut/file", "untracked");
        fixture.write("target/module/file", "ignored");
        for path in [
            "cache/module",
            "cache",
            "target/module",
            "target",
            "tracked",
        ] {
            if path == "cache" {
                lock(&clone.join("cache/shut"), 0o000);
            }
            lock(&clone.join(path), 0o555);
        }
        fixture.is_like_origin();
        assert!(!clone.join("cache").exists());
        for ignored in ["target", "target/module"] {
            let mode = fs::metadata(clone.join(ignored)).unwrap().permissions();
            assert_eq!(mode.mode() & 0o777, 0o555);
            lock(&clone.join(ignored), 0o755);
        }
    }

    #[test]
    fn an_index_that_cannot_be_read_is_made_again() {
        let fixture = Fixture::new();
        for broken in ["", "DIRC"] {
            fixture.write(".git/index", broken);
            fixture.is_like_origin();
        }
    }

    #[test]
    fn tags_are_those_of_origin() {
        let fixture = Fixture::new();
        let (origin, clone) = (&fixture.origin, &fixture.clone);
        commit(clone, "committed", "text");
        run(clone, &["tag", "v1"]);
        run(clone, &["tag", "mine"]);
        run(origin, &["tag", "v1"]);
        fixture.is_like_origin();
        assert_eq!(said(clone, &["tag"]), "v1");
        assert_eq!(
            said(clone, &["rev-parse", "v1"]),
            said(origin, &["rev-parse", "v1"])
        );
    }

    #[test]
    fn what_is_ignored_is_what_origins_default_branch_ignores() {
        let fixture = Fixture::new();
        fixture.write(".env", "ignored");
        commit(&fixture.clone, ".gitignore", "/target/\n.env\n/later\n");
        fixture.write(".gitignore", "/later\n");
        fixture.write("later", "ignored by the last Task only");
        commit(&fixture.clone, "package/.gitignore", "dist\n");
        fixture.write("package/dist/built", "ignored by the last Task only");
        fixture.is_like_origin();
        assert!(!fixture.clone.join("package").exists());
        assert!(fixture.clone.join(".env").exists());
        assert!(!fixture.clone.join("later").exists());
    }

    #[test]
    fn origin_is_fresh_afterwards_and_its_default_branch_is_the_one_it_has_now() {
        let fixture = Fixture::new();
        let (origin, clone) = (&fixture.origin, &fixture.clone);
        run(origin, &["branch", "merged"]);
        run(clone, &["fetch", "--quiet"]);
        run(origin, &["branch", "--quiet", "-D", "merged"]);
        run(origin, &["branch", "merged/deeper"]);
        run(origin, &["checkout", "--quiet", "-b", "trunk"]);
        commit(origin, "newer", "text");
        run(
            clone,
            &[
                "config",
                "remote.origin.fetch",
                "+refs/heads/main:refs/remotes/origin/main",
            ],
        );
        assert_eq!(reset(clone).unwrap(), "origin/trunk");
        assert!(clone.join("newer").exists());
        let list = ["for-each-ref", "--format=%(refname)", "refs/remotes"];
        assert_eq!(
            said(clone, &list),
            "refs/remotes/origin/HEAD\nrefs/remotes/origin/main\n\
             refs/remotes/origin/merged/deeper\nrefs/remotes/origin/trunk"
        );
    }

    #[test]
    fn what_was_cut_short_does_not_stand_in_the_way() {
        let fixture = Fixture::new();
        let clone = &fixture.clone;
        let half_done = |arguments: &[&str]| {
            assert!(brig_testkit::git(clone, arguments).is_err());
        };
        for how in ["rebase", "merge", "cherry-pick"] {
            run(clone, &["checkout", "--quiet", "-b", "one"]);
            commit(clone, "README.md", "one");
            run(clone, &["checkout", "--quiet", "-b", "two", "origin/main"]);
            commit(clone, "README.md", "two");
            half_done(&[how, "one"]);
            for lock in ["index.lock", "refs/heads/one.lock", "packed-refs.lock"] {
                write(&clone.join(".git"), lock, "");
            }
            fixture.is_like_origin();
            let status = said(clone, &["status"]);
            assert_eq!(status.lines().count(), 2, "{how}: {status}");
        }
        run(clone, &["bisect", "start"]);
        run(clone, &["bisect", "bad"]);
        fixture.is_like_origin();
        assert!(!said(clone, &["status"]).contains("bisect"));
    }

    #[test]
    fn a_branch_checked_out_in_another_worktree_goes_too() {
        let fixture = Fixture::new();
        let clone = &fixture.clone;
        for path in ["drafts/one", "target/two", "../three"] {
            let branch = path.replace('.', "x");
            run(clone, &["worktree", "add", "--quiet", "-b", &branch, path]);
        }
        fixture.is_like_origin();
        assert_eq!(said(clone, &["worktree", "list"]).lines().count(), 1);
        assert!(!clone.join("drafts").exists());
        assert!(clone.join("target/two/README.md").exists());
        assert!(clone.with_file_name("three").join("README.md").exists());
    }

    #[test]
    fn the_state_of_gh_stack_goes() {
        let fixture = Fixture::new();
        let state = ["gh-stack", "gh-stack.lock", "gh-stack-operation.lock"];
        for name in state {
            write(&fixture.clone.join(".git"), name, "{}");
        }
        fixture.is_like_origin();
        for name in state {
            assert!(!fixture.clone.join(".git").join(name).exists(), "{name}");
        }
    }

    #[test]
    fn hooks_do_not_run() {
        let fixture = Fixture::new();
        let hooks = fixture.clone.join(".git/hooks");
        for name in ["post-checkout", "reference-transaction"] {
            write(&hooks, name, "#!/bin/sh\nexit 1\n");
            let executable = fs::Permissions::from_mode(0o755);
            fs::set_permissions(hooks.join(name), executable).unwrap();
        }
        fixture.is_like_origin();
    }

    #[test]
    fn work_in_a_submodule_goes_too() {
        let (fixture, submodule) = Fixture::with_a_submodule();
        run(&submodule, &["checkout", "--quiet", "-b", "feature"]);
        write(&submodule, "README.md", "stashed");
        run(&submodule, &["stash"]);
        commit(&submodule, "committed", "text");
        write(&submodule, "README.md", "edited");
        write(&submodule, "notes", "untracked");
        write(&submodule, ".env", "ignored");
        run(&fixture.clone, &["checkout", "--quiet", "-b", "feature"]);
        commit(&fixture.clone, "moved", "text");
        fixture.is_like_origin();
        has_no_work_left(&submodule);
        assert!(!submodule.join("committed").exists());
        assert!(!submodule.join("notes").exists());
        assert!(submodule.join(".env").exists());
    }

    #[test]
    fn a_submodule_that_origin_moved_is_fetched() {
        let (fixture, submodule) = Fixture::with_a_submodule();
        let library = fixture.origin.with_file_name("library");
        commit(&library, "newer", "text");
        let theirs = fixture.origin.join("sub");
        run(&theirs, &["pull", "--quiet", "origin", "main"]);
        commit(&fixture.origin, "moved", "text");
        write(&submodule, "README.md", "edited");
        let away = library.with_file_name("away");
        fs::rename(&library, &away).unwrap();
        let error = format!("{:#}", reset(&fixture.clone).unwrap_err());
        assert!(
            error.starts_with("could not fetch the submodule "),
            "{error}"
        );
        fs::rename(&away, &library).unwrap();
        fixture.is_like_origin();
        assert!(submodule.join("newer").exists());
    }

    #[test]
    fn a_submodule_whose_repository_is_damaged_is_emptied() {
        for is_directory in [true, false] {
            let (fixture, submodule) = Fixture::with_a_submodule();
            delete(&submodule.join(".git")).unwrap();
            if is_directory {
                fs::create_dir(submodule.join(".git")).unwrap();
            } else {
                write(&submodule, ".git", "gitdir: ../.git/modules/gone\n");
            }
            fixture.is_like_origin();
            assert_eq!(entries(&submodule).unwrap(), Vec::<PathBuf>::new());
        }
    }

    #[test]
    fn a_submodule_that_is_not_there_leaves_no_repository_behind() {
        let (fixture, submodule) = Fixture::with_a_submodule();
        run(&submodule, &["branch", "work"]);
        run(&fixture.clone, &["rm", "--quiet", "sub"]);
        let library = fixture.origin.with_file_name("library");
        let library = library.to_str().unwrap();
        run(
            &fixture.clone,
            &["submodule", "--quiet", "add", library, "in/another"],
        );
        commit(&fixture.clone, "committed", "text");
        fixture.is_like_origin();
        assert!(!fixture.clone.join("in").exists());
        assert!(!fixture.clone.join(".git/modules/sub").exists());
        assert!(!fixture.clone.join(".git/modules/in/another").exists());
        run(
            &fixture.clone,
            &["submodule", "--quiet", "update", "--init"],
        );
        assert!(!said(&submodule, &["branch"]).contains("work"));
    }

    #[test]
    fn nothing_is_discarded_while_origin_cannot_be_reached() {
        let fixture = Fixture::new();
        run(&fixture.clone, &["checkout", "--quiet", "-b", "feature"]);
        fixture.write("notes", "untracked");
        let away = fixture.origin.with_file_name("away");
        fs::rename(&fixture.origin, &away).unwrap();
        let error = format!("{:#}", reset(&fixture.clone).unwrap_err());
        assert!(error.starts_with("`git fetch` ended with "), "{error}");
        assert!(fixture.clone.join("notes").exists());
        fs::rename(&away, &fixture.origin).unwrap();
        fixture.is_like_origin();
    }

    #[test]
    fn a_directory_that_is_no_clone_is_left_alone() {
        let directory = tempfile::tempdir().unwrap();
        write(directory.path(), "notes", "text");
        let error = format!("{:#}", reset(directory.path()).unwrap_err());
        assert!(error.contains("not a git repository"), "{error}");
        assert!(directory.path().join("notes").exists());
    }
}
