use std::ffi::OsStr;
use std::io::{self, Write};
use std::process::{Command, Output, Stdio};

use anyhow::{Context, Result, bail};

const PROGRAM: &str = "sbx";
const TESTED_VERSION: &str = "v0.57.0";

pub struct Sandbox {
    name: String,
}

impl Sandbox {
    pub fn of_worker(worker: &str) -> Self {
        Self {
            name: format!("brig-{worker}"),
        }
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn exists(&self) -> Result<bool> {
        let listed = answer_of(&mut sbx(["ls", "--quiet"]))?;
        Ok(listed.lines().any(|name| name.trim() == self.name))
    }

    pub fn create<'a>(
        &self,
        kits: impl IntoIterator<Item = &'a OsStr>,
        variables: &[(&str, &str)],
        secret: (&str, &str),
    ) -> Result<()> {
        let mut command = sbx(["create", "claude", "--name", &self.name, "--skills", "off"]);
        for kit in kits {
            command.arg("--kit").arg(kit);
        }
        for (name, value) in variables {
            command.args(["--env", &format!("{name}={value}")]);
        }
        let (name, value) = secret;
        command.args(["--env", name]).env(name, value);
        let status = command
            .stdout(io::stderr())
            .status()
            .context("could not start `sbx`")?;
        if status.success() {
            Ok(())
        } else {
            bail!("`sbx create` ended with {status}")
        }
    }

    pub fn allow_network(&self, resource: &str) -> Result<()> {
        let words = ["policy", "allow", "network", "--sandbox"];
        answer_of(sbx(words).args([&self.name, resource]))?;
        Ok(())
    }

    pub fn run(&self, words: &[&str]) -> Result<String> {
        answer_of(sbx(["exec", &self.name]).args(words))
    }

    pub fn run_with_input(&self, words: &[&str], input: &[u8]) -> Result<()> {
        let mut command = sbx(["exec", "--interactive", &self.name]);
        let mut child = command
            .args(words)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .context("could not start `sbx`")?;
        let written = child
            .stdin
            .take()
            .map_or(Ok(()), |mut stdin| stdin.write_all(input));
        checked(&command, &child.wait_with_output()?)?;
        written.context("could not send all of it to `sbx exec`")
    }

    pub fn holds(&self, (name, value): (&str, &str)) -> bool {
        self.run(&["printenv", name])
            .is_ok_and(|answer| answer.trim_end() == value)
    }

    pub fn remove(&self) -> Result<()> {
        answer_of(&mut sbx(["rm", "--force", &self.name]))?;
        Ok(())
    }
}

pub fn warn_of_another_version() -> Result<()> {
    let answer = answer_of(&mut sbx(["version"]))
        .context("Brig makes a Sandbox with Docker's `sbx`, which has to be installed")?;
    let version = version_in(&answer);
    if version != Some(TESTED_VERSION) {
        let version = version.unwrap_or("of a version that `sbx version` does not say");
        writeln!(
            io::stderr(),
            "warning: the installed sbx is {version}, and Brig was tested against {TESTED_VERSION}"
        )?;
    }
    Ok(())
}

fn version_in(answer: &str) -> Option<&str> {
    answer.split_whitespace().find(|word| {
        word.strip_prefix('v')
            .is_some_and(|rest| rest.starts_with(|first: char| first.is_ascii_digit()))
    })
}

fn sbx<'a>(words: impl IntoIterator<Item = &'a str>) -> Command {
    let mut command = Command::new(PROGRAM);
    command.args(words).env_remove("SSH_AUTH_SOCK");
    command
}

fn answer_of(command: &mut Command) -> Result<String> {
    let output = command.output().context("could not start `sbx`")?;
    checked(command, &output)?;
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

fn checked(command: &Command, output: &Output) -> Result<()> {
    if output.status.success() {
        return Ok(());
    }
    let word = command.get_args().next().unwrap_or_default().display();
    let said = [&output.stderr, &output.stdout]
        .map(|bytes| String::from_utf8_lossy(bytes).trim().to_owned())
        .into_iter()
        .filter(|text| !text.is_empty())
        .collect::<Vec<_>>()
        .join("\n");
    let status = output.status;
    if said.is_empty() {
        bail!("`sbx {word}` ended with {status}")
    }
    bail!("`sbx {word}` ended with {status}: {said}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_version_is_the_word_that_looks_like_one() {
        let answer = "sbx version v0.57.0 9d19048e5ee8fb0c (build 49778848696.1)\n";
        assert_eq!(version_in(answer), Some("v0.57.0"));
        for answer in ["", "sbx version", "sbx version unknown v"] {
            assert_eq!(version_in(answer), None, "{answer:?}");
        }
    }
}
