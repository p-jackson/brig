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
