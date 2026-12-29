use std::ffi::OsStr;
use std::fs;
use std::path::Path;
use std::process::Command;

use anyhow::{Context, Result, ensure};

pub fn fixture_checkout(directory: &Path, origin: &str) -> Result<()> {
    fs::create_dir_all(directory)?;
    git(directory, ["init", "--quiet", "--initial-branch", "main"])?;
    git(directory, ["remote", "add", "origin", origin])?;
    fs::write(directory.join("README.md"), "A fixture\n")?;
    fs::write(directory.join(".gitignore"), "/target/\n.env\n")?;
    git(directory, ["add", "."])?;
    git(directory, ["commit", "--quiet", "--message", "Start"])
}

pub fn git(directory: &Path, arguments: impl IntoIterator<Item = impl AsRef<OsStr>>) -> Result<()> {
    let output = Command::new("git")
        .current_dir(directory)
        .args(["-c", "user.name=Ada", "-c", "user.email=ada@example.com"])
        .args(arguments)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .output()
        .context("could not start git")?;
    let complaint = String::from_utf8_lossy(&output.stderr);
    ensure!(output.status.success(), "git failed: {complaint}");
    Ok(())
}
