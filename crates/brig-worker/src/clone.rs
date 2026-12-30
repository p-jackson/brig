use std::ffi::OsStr;
use std::io::Write;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use anyhow::{Context, Result, bail};

use crate::sandbox::{delete, entries, is_directory};

const DEFAULT_BRANCH: &str = "refs/remotes/origin/HEAD";
const SETTINGS: [&str; 5] = [
    "advice.detachedHead=false",
    "core.fsmonitor=false",
    "core.hooksPath=/dev/null",
    "core.sparseCheckout=false",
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
const UNFINISHED: [&str; 7] = [
    "gh-stack",
    "gh-stack.lock",
    "gh-stack-operation.lock",
    "rebase-apply",
    "rebase-merge",
    "sequencer",
    "worktrees",
];
const SUBMODULE: &[u8] = b"160000";
const LEFT_OUT: u8 = b'S';

struct Tracked {
    is_left_out: bool,
    is_submodule: bool,
    commit: String,
    path: Vec<u8>,
}

pub fn reset(clone: &Path) -> Result<String> {
    delete_locks(&git_directory(clone)?)?;
    let fetch = ["fetch", "--quiet", "--prune", "--no-recurse-submodules"];
    let every_branch = ["origin", "+refs/heads/*:refs/remotes/origin/*"];
    git(clone, &[&fetch[..], &every_branch].concat())?;
    git(clone, &["remote", "set-head", "origin", "--auto"])?;
    start_from(clone, DEFAULT_BRANCH)?;
    text(git(clone, &["rev-parse", "--abbrev-ref", DEFAULT_BRANCH])?)
}

fn start_from(top: &Path, commit: &str) -> Result<()> {
    let git_directory = git_directory(top)?;
    for name in UNFINISHED {
        delete_naming_it(&git_directory.join(name))?;
    }
    track_what_was_left_out(top)?;
    git(top, &["checkout", "--quiet", "--force", "--detach", commit])?;
    git(top, &["bisect", "reset", "HEAD"])?;
    git(top, &["clean", "--quiet", "-d", "--force", "--force"])?;
    git(top, &["stash", "clear"])?;
    delete_branches(top)?;
    for submodule in tracked(top)?.into_iter().filter(|file| file.is_submodule) {
        let directory = top.join(OsStr::from_bytes(&submodule.path));
        if is_directory(&directory)? && directory.join(".git").exists() {
            let recorded = format!("{}^{{commit}}", submodule.commit);
            let has_it = git(&directory, &["cat-file", "-e", &recorded]).is_ok();
            start_from(&directory, if has_it { &recorded } else { "HEAD" })?;
        }
    }
    Ok(())
}

fn track_what_was_left_out(top: &Path) -> Result<()> {
    let mut paths = Vec::new();
    for file in tracked(top)?.into_iter().filter(|file| file.is_left_out) {
        paths.extend(file.path);
        paths.push(0);
    }
    if !paths.is_empty() {
        let track = ["update-index", "-z", "--no-skip-worktree", "--stdin"];
        git_given(top, &track, &paths)?;
    }
    Ok(())
}

fn delete_branches(top: &Path) -> Result<()> {
    let list = ["for-each-ref", "--format=%(refname:lstrip=2)", "refs/heads"];
    let listed = git(top, &list)?;
    let branches = listed.split(|&byte| byte == b'\n');
    let mut arguments = ["branch", "--quiet", "-D", "--"].map(OsStr::new).to_vec();
    let before = arguments.len();
    arguments.extend(
        branches
            .filter(|name| !name.is_empty())
            .map(OsStr::from_bytes),
    );
    if arguments.len() > before {
        git(top, &arguments)?;
    }
    Ok(())
}

fn tracked(top: &Path) -> Result<Vec<Tracked>> {
    let listing = git(top, &["ls-files", "-v", "--stage", "-z"])?;
    listing
        .split(|&byte| byte == 0)
        .filter(|entry| !entry.is_empty())
        .map(|entry| parse(entry).context("could not understand what `git ls-files` printed"))
        .collect()
}

fn parse(entry: &[u8]) -> Option<Tracked> {
    let tab = entry.iter().position(|&byte| byte == b'\t')?;
    let (about, path) = entry.split_at_checked(tab)?;
    let mut words = about.split(|&byte| byte == b' ');
    let tag = words.next()?.first()?;
    let mode = words.next()?;
    Some(Tracked {
        is_left_out: tag.to_ascii_uppercase() == LEFT_OUT,
        is_submodule: mode == SUBMODULE,
        commit: str::from_utf8(words.next()?).ok()?.into(),
        path: path.get(1..)?.to_vec(),
    })
}

fn git_directory(top: &Path) -> Result<PathBuf> {
    let question = ["rev-parse", "--path-format=absolute", "--git-common-dir"];
    Ok(text(git(top, &question)?)?.into())
}

fn delete_locks(git_directory: &Path) -> Result<()> {
    let mut waiting = vec![git_directory.to_owned()];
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

fn delete_naming_it(path: &Path) -> Result<()> {
    delete(path).with_context(|| format!("could not delete {}", path.display()))
}

fn text(answer: Vec<u8>) -> Result<String> {
    let answer = String::from_utf8(answer).context("git printed what is not UTF-8")?;
    Ok(answer.trim_end().into())
}

fn git(directory: &Path, arguments: &[impl AsRef<OsStr>]) -> Result<Vec<u8>> {
    git_given(directory, arguments, &[])
}

fn git_given(directory: &Path, arguments: &[impl AsRef<OsStr>], input: &[u8]) -> Result<Vec<u8>> {
    let mut command = Command::new("git");
    for variable in VARIABLES_THAT_POINT_GIT_ELSEWHERE {
        command.env_remove(variable);
    }
    for setting in SETTINGS {
        command.args(["-c", setting]);
    }
    let mut child = command
        .args(arguments)
        .current_dir(directory)
        .env("GIT_TERMINAL_PROMPT", "0")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .with_context(|| format!("could not start `git` in {}", directory.display()))?;
    let written = child.stdin.take().map(|mut stdin| stdin.write_all(input));
    let output = child.wait_with_output()?;
    if !output.status.success() {
        let said = String::from_utf8_lossy(&output.stderr);
        let word = arguments.first().map_or_default(AsRef::as_ref);
        let word = word.display();
        bail!("`git {word}` ended with {}: {}", output.status, said.trim())
    }
    written.transpose().context("could not send all to `git`")?;
    Ok(output.stdout)
}

#[cfg(test)]
mod tests {
    use std::fs;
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
        text(git(directory, arguments).unwrap()).unwrap()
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
        }
    }

    #[test]
    fn what_is_ignored_is_what_origins_default_branch_ignores() {
        let fixture = Fixture::new();
        fixture.write(".env", "ignored");
        commit(&fixture.clone, ".gitignore", "/target/\n.env\n/later\n");
        fixture.write(".gitignore", "/later\n");
        fixture.write("later", "ignored by the last Task only");
        fixture.is_like_origin();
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
    fn a_submodule_that_lacks_the_recorded_commit_is_left_without_work() {
        let (fixture, submodule) = Fixture::with_a_submodule();
        commit(&fixture.origin.join("sub"), "newer", "text");
        commit(&fixture.origin, "moved", "text");
        write(&submodule, "README.md", "edited");
        reset(&fixture.clone).unwrap();
        assert_eq!(said(&submodule, &["status", "--porcelain"]), "");
        assert_eq!(said(&fixture.clone, &["status", "--porcelain"]), " M sub");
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
