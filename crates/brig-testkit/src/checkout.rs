use std::ffi::OsStr;
use std::fs;
use std::path::Path;
use std::process::Command;

use anyhow::{Context, Result, ensure};

pub fn fixture_checkout(directory: &Path, origin: &str) -> Result<()> {
    fs::create_dir_all(directory)?;
    git(directory, ["init", "--quiet", "--initial-branch", "main"])?;
    git(directory, ["remote", "add", "origin", origin])?;
    git(directory, ["config", "receive.autoGC", "false"])?;
    fs::write(directory.join("README.md"), "A fixture\n")?;
    fs::write(directory.join(".gitignore"), "/target/\n.env\n")?;
    git(directory, ["add", "."])?;
    git(directory, ["commit", "--quiet", "--message", "Start"])?;
    knows_origin_as_it_is(directory)
}

fn knows_origin_as_it_is(checkout: &Path) -> Result<()> {
    let (head, main) = ("refs/remotes/origin/HEAD", "refs/remotes/origin/main");
    git(checkout, ["update-ref", main, "HEAD"])?;
    git(checkout, ["symbolic-ref", head, main])
}

pub const SANDBOX_UPLOAD: [&str; 2] = ["fixture-upload", "of-a-sandbox"];

pub fn add_remote_of_sandbox(checkout: &Path, sandbox: &str) -> Result<()> {
    let upload = format!("sbx {}", SANDBOX_UPLOAD.join(" "));
    let setting = |name| format!("remote.sandbox-{sandbox}.{name}");
    git(checkout, ["config", &setting("url"), "/workspace"])?;
    git(checkout, ["config", &setting("uploadpack"), &upload])
}

pub fn commit(directory: &Path, files: &[(&str, &str)]) -> Result<String> {
    for (name, text) in files {
        let file = directory.join(name);
        fs::create_dir_all(file.parent().context("a file is in a directory")?)?;
        fs::write(file, text)?;
    }
    git(directory, ["add", "."])?;
    git(directory, ["commit", "--quiet", "--message", "Change"])?;
    head(directory)
}

pub fn head(directory: &Path) -> Result<String> {
    let output = Command::new("git")
        .current_dir(directory)
        .args(["rev-parse", "HEAD"])
        .output()?;
    Ok(String::from_utf8(output.stdout)?.trim_end().into())
}

pub fn leave_packs_that_git_would_merge(directory: &Path) -> Result<()> {
    let before = head(directory)?;
    git(directory, ["config", "gc.autoPackLimit", "1"])?;
    git(directory, ["config", "gc.autoDetach", "false"])?;
    for name in ["one", "two", "three"] {
        commit(directory, &[(name, name)])?;
        git(directory, ["repack", "--quiet", "-d"])?;
    }
    git(directory, ["reset", "--quiet", "--hard", &before])
}

pub fn packs_in(directory: &Path) -> Result<usize> {
    let asked = ["rev-parse", "--path-format=absolute", "--git-path"];
    let output = Command::new("git")
        .current_dir(directory)
        .args(asked)
        .arg("objects/pack")
        .output()?;
    let path = String::from_utf8(output.stdout)?;
    let mut packs = 0;
    for file in fs::read_dir(path.trim_end())? {
        packs += usize::from(file?.path().extension() == Some("pack".as_ref()));
    }
    Ok(packs)
}

pub fn git(directory: &Path, arguments: impl IntoIterator<Item = impl AsRef<OsStr>>) -> Result<()> {
    let output = Command::new("git")
        .current_dir(directory)
        .args(["-c", "user.name=Ada", "-c", "user.email=ada@example.com"])
        .args(["-c", "maintenance.auto=false"])
        .args(arguments)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .output()
        .context("could not start git")?;
    let complaint = String::from_utf8_lossy(&output.stderr);
    ensure!(output.status.success(), "git failed: {complaint}");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_commit_starts_no_maintenance_that_could_disturb_the_next_command() {
        let directory = tempfile::tempdir().unwrap();
        fixture_checkout(directory.path(), "nowhere").unwrap();
        leave_packs_that_git_would_merge(directory.path()).unwrap();
        commit(directory.path(), &[("new", "new")]).unwrap();
        assert_eq!(packs_in(directory.path()).unwrap(), 3);
        let maintained = ["-c", "maintenance.auto=true", "commit", "--allow-empty"];
        let quietly = ["--quiet", "--message", "Empty"];
        git(directory.path(), [&maintained[..], &quietly].concat()).unwrap();
        assert!(packs_in(directory.path()).unwrap() < 3);
    }

    #[test]
    fn a_push_to_a_fixture_starts_no_maintenance_there() {
        let directory = tempfile::tempdir().unwrap();
        let (fixture, clone) = (directory.path().join("one"), directory.path().join("two"));
        fixture_checkout(&fixture, "nowhere").unwrap();
        git(directory.path(), ["clone", "--quiet", "one", "two"]).unwrap();
        leave_packs_that_git_would_merge(&fixture).unwrap();
        commit(&clone, &[("new", "new")]).unwrap();
        let push = ["push", "--quiet", "origin"];
        git(&clone, [&push[..], &["HEAD:refs/heads/next"]].concat()).unwrap();
        assert_eq!(packs_in(&fixture).unwrap(), 3);
        git(&fixture, ["config", "receive.autoGC", "true"]).unwrap();
        git(&clone, [&push[..], &["HEAD:refs/heads/last"]].concat()).unwrap();
        assert!(packs_in(&fixture).unwrap() < 3);
    }
}
