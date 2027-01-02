use std::path::Path;
use std::process::Stdio;

use anyhow::{Context, Error, Result, bail};
use brig_coordinator::{OF_ORIGIN, git_in};
use brig_proto::host::GitHubRepository;

const SSH_FORMS: [&str; 2] = ["git@github.com:", "ssh://git@github.com/"];

pub enum Update {
    Done,
    LeftAsItWas(Error),
}

pub fn bring_up_to_date(checkout: &Path, check: impl Fn() -> Result<()>) -> Result<Update> {
    let before = git(checkout, &["rev-parse", "HEAD"])?;
    let Err(error) = move_forward(checkout).and_then(|()| check()) else {
        return Ok(Update::Done);
    };
    put_back(checkout, &before)
        .and_then(|()| check())
        .with_context(|| {
            format!(
                "could not put the checkout back to {before} after bringing it up to date failed: \
                 {error:#}"
            )
        })?;
    Ok(Update::LeftAsItWas(error))
}

fn move_forward(checkout: &Path) -> Result<()> {
    let head = git(checkout, &["ls-remote", "--symref", "origin", "HEAD"])?;
    let branch = head
        .lines()
        .find_map(|line| {
            line.strip_prefix("ref: refs/heads/")?
                .strip_suffix("\tHEAD")
        })
        .context("`origin` has no default branch")?;
    let newest = format!("refs/remotes/origin/{branch}");
    let branch_here = format!("refs/heads/{branch}");
    let to_fetch = format!("+{branch_here}:{newest}");
    let fetch = ["fetch", "--quiet", "--no-recurse-submodules"];
    git(checkout, &[&fetch[..], &["origin", &to_fetch]].concat())?;
    git(checkout, &["remote", "set-head", "origin", branch])?;
    git(checkout, &["update-ref", "--no-deref", "-d", OF_ORIGIN])?;
    let checked_out = git(checkout, &["rev-parse", "--symbolic-full-name", "HEAD"])?;
    if checked_out == branch_here {
        git(checkout, &["merge", "--quiet", "--ff-only", &newest])?;
        update_submodules(checkout)
    } else {
        let forward = format!("{newest}:{branch_here}");
        git(checkout, &[&fetch[..], &[".", &forward]].concat()).map(drop)
    }
}

fn put_back(checkout: &Path, before: &str) -> Result<()> {
    if git(checkout, &["rev-parse", "HEAD"])? == before {
        return Ok(());
    }
    git(checkout, &["reset", "--quiet", "--keep", before])?;
    update_submodules(checkout)
}

fn update_submodules(checkout: &Path) -> Result<()> {
    git(checkout, &["submodule", "--quiet", "update", "--recursive"]).map(drop)
}

pub fn addresses(checkout: &Path) -> Result<Vec<String>> {
    let followed = git(checkout, &["ls-remote", "--get-url", "origin"])?;
    let configured = git(
        checkout,
        &["config", "--default", "", "--get", "remote.origin.url"],
    )?;
    let mut addresses = vec![configured, followed];
    addresses.dedup();
    addresses.retain(|address| !address.is_empty());
    Ok(addresses)
}

pub fn rewrites_to_https(github: &GitHubRepository, addresses: &[String]) -> Vec<(String, String)> {
    let GitHubRepository { owner, name } = github;
    let forms = SSH_FORMS.map(|form| ("https://github.com/".to_owned(), form.to_owned()));
    let of_origin = addresses.iter().map(|address| {
        let ending = address.strip_suffix(".git").map_or("", |_| ".git");
        let https = format!("https://github.com/{owner}/{name}{ending}");
        (https, address.clone())
    });
    forms
        .into_iter()
        .chain(of_origin)
        .map(|(https, address)| (format!("url.{https}.insteadOf"), address))
        .collect()
}

fn git(checkout: &Path, arguments: &[&str]) -> Result<String> {
    let output = git_in(checkout)
        .args(["-c", "submodule.recurse=false"])
        .args(arguments)
        .stdin(Stdio::null())
        .output()
        .context("could not start `git`")?;
    if !output.status.success() {
        let said = String::from_utf8_lossy(&output.stderr);
        let word = arguments.first().copied().unwrap_or_default();
        bail!("`git {word}` ended with {}: {}", output.status, said.trim())
    }
    Ok(String::from_utf8_lossy(&output.stdout).trim().to_owned())
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::PathBuf;

    use brig_testkit::{fixture_checkout, leave_packs_that_git_would_merge, packs_in};
    use tempfile::TempDir;

    use super::*;

    struct Fixture {
        _directory: TempDir,
        upstream: PathBuf,
        checkout: PathBuf,
    }

    impl Fixture {
        fn new() -> Self {
            let directory = tempfile::tempdir().unwrap();
            let upstream = directory.path().join("upstream");
            let checkout = directory.path().join("checkout");
            fixture_checkout(&upstream, "nowhere").unwrap();
            let (from, to) = (upstream.to_str().unwrap(), checkout.to_str().unwrap());
            run(directory.path(), &["clone", "--quiet", from, to]);
            Self {
                _directory: directory,
                upstream,
                checkout,
            }
        }

        fn is_at_the_newest(&self) -> bool {
            let newest = git(&self.upstream, &["rev-parse", "HEAD"]).unwrap();
            git(&self.checkout, &["rev-parse", "refs/heads/main"]).unwrap() == newest
        }
    }

    fn run(directory: &Path, arguments: &[&str]) {
        let allow = ["-c", "protocol.file.allow=always"];
        brig_testkit::git(directory, [&allow[..], arguments].concat()).unwrap();
    }

    fn is_clean(checkout: &Path) -> Result<()> {
        let status = git(checkout, &["status", "--porcelain", "--ignored"])?;
        anyhow::ensure!(status.is_empty(), "not clean: {status}");
        Ok(())
    }

    fn update(checkout: &Path) -> Option<String> {
        match bring_up_to_date(checkout, || is_clean(checkout)).unwrap() {
            Update::Done => None,
            Update::LeftAsItWas(error) => Some(error.to_string()),
        }
    }

    fn with_a_submodule() -> (Fixture, PathBuf) {
        let fixture = Fixture::new();
        let library = fixture.upstream.with_file_name("library");
        fixture_checkout(&library, "nowhere").unwrap();
        let from = library.to_str().unwrap();
        run(
            &fixture.upstream,
            &["submodule", "--quiet", "add", from, "sub"],
        );
        run(
            &fixture.upstream,
            &["commit", "--quiet", "--message", "Sub"],
        );
        let checkout = &fixture.checkout;
        run(checkout, &["pull", "--quiet", "--ff-only"]);
        run(checkout, &["submodule", "--quiet", "update", "--init"]);
        for each in [checkout, &checkout.join("sub")] {
            run(each, &["config", "protocol.file.allow", "always"]);
        }
        is_clean(checkout).unwrap();
        (fixture, library)
    }

    fn move_submodule(upstream: &Path) {
        commit(&upstream.join("sub"), "newer");
        commit(upstream, "moved");
    }

    fn commit(directory: &Path, file: &str) {
        fs::write(directory.join(file), file).unwrap();
        run(directory, &["add", "."]);
        run(directory, &["commit", "--quiet", "--message", file]);
    }

    #[test]
    fn the_default_branch_is_moved_forward_whether_or_not_it_is_checked_out() {
        for before in [&[][..], &["switch", "--quiet", "--create", "other"]] {
            let fixture = Fixture::new();
            if !before.is_empty() {
                run(&fixture.checkout, before);
            }
            commit(&fixture.upstream, "new");
            assert!(!fixture.is_at_the_newest());
            assert_eq!(update(&fixture.checkout), None);
            assert!(fixture.is_at_the_newest());
            let is_checked_out = before.is_empty();
            assert_eq!(fixture.checkout.join("new").exists(), is_checked_out);
            let status = git(&fixture.checkout, &["status", "--porcelain"]).unwrap();
            assert_eq!(status, "");
        }
    }

    #[test]
    fn what_brig_fetched_of_an_older_origin_is_forgotten() {
        let fixture = Fixture::new();
        run(&fixture.checkout, &["update-ref", OF_ORIGIN, "HEAD"]);
        commit(&fixture.upstream, "new");
        assert_eq!(update(&fixture.checkout), None);
        assert_eq!(
            git(&fixture.checkout, &["for-each-ref", "refs/brig"]).unwrap(),
            ""
        );
    }

    #[test]
    fn a_default_branch_that_has_another_name_by_now_is_followed() {
        let fixture = Fixture::new();
        run(&fixture.upstream, &["branch", "--move", "main", "trunk"]);
        commit(&fixture.upstream, "new");
        assert_eq!(update(&fixture.checkout), None);
        let trunk = git(&fixture.checkout, &["rev-parse", "refs/heads/trunk"]).unwrap();
        assert_eq!(
            trunk,
            git(&fixture.upstream, &["rev-parse", "HEAD"]).unwrap()
        );
    }

    #[test]
    fn a_branch_that_went_its_own_way_is_left_as_it_is() {
        for before in [&[][..], &["switch", "--quiet", "--create", "other"]] {
            let fixture = Fixture::new();
            commit(&fixture.upstream, "theirs");
            commit(&fixture.checkout, "ours");
            if !before.is_empty() {
                run(&fixture.checkout, before);
            }
            let main = || git(&fixture.checkout, &["rev-parse", "refs/heads/main"]).unwrap();
            let ours = main();
            assert!(update(&fixture.checkout).is_some());
            assert_eq!(main(), ours);
        }
    }

    #[test]
    fn a_submodule_moves_with_the_checkout() {
        let (fixture, library) = with_a_submodule();
        move_submodule(&fixture.upstream);
        run(
            &fixture.upstream.join("sub"),
            &["push", "--quiet", "origin", "HEAD:refs/heads/next"],
        );
        assert!(library.exists());
        assert_eq!(update(&fixture.checkout), None);
        assert!(fixture.is_at_the_newest());
        assert!(fixture.checkout.join("sub/newer").exists());
    }

    #[test]
    fn no_maintenance_is_started_in_the_checkout_or_its_submodules() {
        let (fixture, _) = with_a_submodule();
        let sub = fixture.checkout.join("sub");
        for each in [&fixture.checkout, &sub] {
            leave_packs_that_git_would_merge(each).unwrap();
        }
        let packs = || [&fixture.checkout, &sub].map(|each| packs_in(each).unwrap());
        let before = packs();
        move_submodule(&fixture.upstream);
        run(
            &fixture.upstream.join("sub"),
            &["push", "--quiet", "origin", "HEAD:refs/heads/next"],
        );
        assert_eq!(update(&fixture.checkout), None);
        assert!(sub.join("newer").exists());
        assert_eq!(packs(), before);
    }

    #[test]
    fn a_submodule_that_cannot_be_updated_leaves_the_checkout_as_it_was() {
        let (fixture, _) = with_a_submodule();
        move_submodule(&fixture.upstream);
        for _ in 0..2 {
            let error = update(&fixture.checkout).unwrap();
            assert!(error.starts_with("`git submodule` ended with "), "{error}");
            assert!(error.contains("did not contain"), "{error}");
            assert!(!fixture.is_at_the_newest());
            assert!(!fixture.checkout.join("moved").exists());
            is_clean(&fixture.checkout).unwrap();
        }
    }

    #[test]
    fn a_submodule_that_is_gone_upstream_leaves_the_checkout_as_it_was() {
        let (fixture, _) = with_a_submodule();
        run(&fixture.upstream, &["rm", "--quiet", "sub"]);
        commit(&fixture.upstream, "without");
        let error = update(&fixture.checkout).unwrap();
        assert_eq!(error, "not clean: ?? sub/");
        assert!(!fixture.is_at_the_newest());
        assert!(fixture.checkout.join("sub/README.md").exists());
        is_clean(&fixture.checkout).unwrap();
    }

    #[test]
    fn a_checkout_that_cannot_be_put_back_is_an_error() {
        let fixture = Fixture::new();
        commit(&fixture.upstream, "new");
        let refuse = || bail!("never clean");
        let error = bring_up_to_date(&fixture.checkout, refuse).err().unwrap();
        let error = format!("{error:#}");
        assert!(
            error.starts_with("could not put the checkout back to "),
            "{error}"
        );
    }

    #[test]
    fn a_branch_that_is_gone_upstream_does_not_stop_the_default_one() {
        let fixture = Fixture::new();
        run(&fixture.upstream, &["branch", "task"]);
        run(&fixture.checkout, &["fetch", "--quiet", "origin"]);
        run(&fixture.upstream, &["branch", "--delete", "task"]);
        run(&fixture.upstream, &["branch", "task/one"]);
        commit(&fixture.upstream, "new");
        assert_eq!(update(&fixture.checkout), None);
        assert!(fixture.is_at_the_newest());
        git(
            &fixture.checkout,
            &["rev-parse", "refs/remotes/origin/task"],
        )
        .unwrap();
    }

    #[test]
    fn an_origin_that_does_not_answer_is_an_error_with_what_git_said() {
        let fixture = Fixture::new();
        fs::remove_dir_all(&fixture.upstream).unwrap();
        let error = update(&fixture.checkout).unwrap();
        assert!(error.starts_with("`git ls-remote` ended with "), "{error}");
        assert!(error.contains("upstream"), "{error}");
    }

    #[test]
    fn the_addresses_are_the_one_in_the_checkout_and_the_one_git_makes_of_it() {
        let Fixture {
            checkout,
            _directory,
            ..
        } = &Fixture::new();
        let origin = |address| run(checkout, &["remote", "set-url", "origin", address]);
        origin("git@github.com:ada/site.git");
        let plain = "git@github.com:ada/site.git";
        assert_eq!(addresses(checkout).unwrap(), [plain]);
        run(
            checkout,
            &["config", "url.git@github.com:.insteadOf", "gh:"],
        );
        origin("gh:ada/site.git");
        assert_eq!(addresses(checkout).unwrap(), ["gh:ada/site.git", plain]);
        run(checkout, &["remote", "remove", "origin"]);
        assert_eq!(addresses(checkout).unwrap(), ["origin"]);
    }

    #[test]
    fn git_reaches_github_over_https_whatever_the_form_of_the_address() {
        let github = GitHubRepository {
            owner: "ada".into(),
            name: "site".into(),
        };
        for (address, expected) in [
            ("https://github.com/ada/site", "https://github.com/ada/site"),
            (
                "https://ada@github.com/ada/site.git",
                "https://github.com/ada/site.git",
            ),
            ("git@github.com:ada/site", "https://github.com/ada/site"),
            (
                "git@github.com:/ada/site.git",
                "https://github.com/ada/site.git",
            ),
            (
                "ssh://git@ssh.github.com:443/ada/site.git",
                "https://github.com/ada/site.git",
            ),
            ("gh:site", "https://github.com/ada/site"),
        ] {
            let Fixture {
                checkout,
                _directory,
                ..
            } = &Fixture::new();
            for (key, value) in rewrites_to_https(&github, &[address.into()]) {
                run(checkout, &["config", "--add", &key, &value]);
            }
            let followed = |address: &str| {
                run(checkout, &["remote", "set-url", "origin", address]);
                git(checkout, &["ls-remote", "--get-url", "origin"]).unwrap()
            };
            assert_eq!(followed(address), expected);
            for other in ["git@github.com:", "ssh://git@github.com/"] {
                let other = format!("{other}ada/site-two.git");
                let https = "https://github.com/ada/site-two.git";
                assert_eq!(followed(&other), https, "{address}");
            }
        }
    }
}
