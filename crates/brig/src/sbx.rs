use std::collections::BTreeMap;
use std::ffi::OsString;
use std::io::{self, Write};
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Command, Output, Stdio};
use std::time::Duration;

use anyhow::{Context, Result, bail};
use brig_coordinator::git_in;
use serde::Deserialize;
use serde_json::Value;
use tokio::process;
use tokio::time::timeout;

pub const SSH_AGENT: &str = "SSH_AUTH_SOCK";
const PROGRAM: &str = "sbx";
const TESTED_VERSION: &str = "v0.57.0";
const LIST: [&str; 2] = ["ls", "--json"];
const NOT_A_LISTING: &str = "could not understand what `sbx ls --json` printed";
const STOPPED: &str = "stopped";
const TIME_TO_END_CLAUDE: Duration = Duration::from_secs(5);
const TIME_TO_ANSWER: Duration = Duration::from_secs(15);
const NO_SECRET: &str = "no secret found for service";

pub struct Sandbox {
    name: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum State {
    Missing,
    Unknown,
    Is(String),
}

pub struct Listing(BTreeMap<String, State>);

#[derive(Deserialize)]
struct Listed {
    name: String,
    #[serde(default)]
    status: Value,
    #[serde(default)]
    state: Value,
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

    pub fn state(&self, listing: Option<&Listing>) -> State {
        match listing {
            None => State::Unknown,
            Some(Listing(sandboxes)) => {
                sandboxes.get(&self.name).cloned().unwrap_or(State::Missing)
            }
        }
    }

    pub async fn state_now(&self) -> Result<State> {
        let listing = Listing::parse(&answer_apart(sbx(LIST), TIME_TO_ANSWER).await?)
            .context(NOT_A_LISTING)?;
        Ok(self.state(Some(&listing)))
    }

    pub fn delete_leftover_refs(&self, checkout: &Path) -> Result<()> {
        if !checkout.try_exists()? {
            return Ok(());
        }
        let refs = format!("refs/sandboxes/{}/", self.name);
        let mut command = git_in(checkout);
        let found = command
            .args(["for-each-ref", "--format=delete %(refname)", &refs])
            .output()
            .context("could not start `git`")?;
        if !found.status.success() {
            bail!("{}", first_line(&found.stderr))
        }
        if found.stdout.is_empty() {
            return Ok(());
        }
        let mut command = git_in(checkout);
        command.args(["update-ref", "--no-deref", "--stdin"]);
        let (deleted, written) =
            given(&mut command, &found.stdout).context("could not start `git`")?;
        if !deleted.status.success() {
            bail!("{}", first_line(&deleted.stderr))
        }
        written.context("could not send all of it to `git update-ref`")
    }

    pub fn create(
        &self,
        kits: &[OsString],
        variables: &[(&str, &str)],
        secret: (&str, &str),
        checkout: Option<&str>,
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
        if let Some(checkout) = checkout {
            command.args(["--clone", checkout]);
        }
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

    pub fn set_github_token(&self, command: &str) -> Result<()> {
        let words = ["secret", "set", "github", "--sandbox"];
        answer_of(sbx(words).args([&self.name, "--no-input", "--command", command]))?;
        Ok(())
    }

    pub fn remove_github_token(&self) -> Result<()> {
        let words = ["secret", "rm", "github", "--force", "--sandbox"];
        match answer_of(sbx(words).arg(&self.name)) {
            Err(error) if !error.to_string().contains(NO_SECRET) => Err(error),
            _ => Ok(()),
        }
    }

    pub fn run(&self, words: &[&str]) -> Result<String> {
        answer_of(sbx(["exec", &self.name]).args(words))
    }

    pub fn run_with_input(&self, words: &[&str], input: &[u8]) -> Result<()> {
        let mut command = sbx(["exec", "--interactive", &self.name]);
        let (output, written) =
            given(command.args(words), input).context("could not start `sbx`")?;
        checked(&command, &output)?;
        written.context("could not send all of it to `sbx exec`")
    }

    pub fn session(&self) -> Command {
        sbx(["run", "--name", &self.name])
    }

    pub fn session_that_works(&self) -> Command {
        sbx(["run", "--name", &self.name, "--", "/brig-work"])
    }

    pub async fn end_claude(&self) -> Result<()> {
        let words = ["exec", &self.name, "pkill", "-TERM", "-x", "claude"];
        answer_apart(sbx(words), TIME_TO_END_CLAUDE).await?;
        Ok(())
    }

    pub async fn stop(&self) -> Result<()> {
        answer_apart(sbx(["stop", &self.name]), TIME_TO_ANSWER).await?;
        Ok(())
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

impl State {
    pub fn may_be_running(&self) -> bool {
        match self {
            Self::Missing => false,
            Self::Unknown => true,
            Self::Is(state) => !state.eq_ignore_ascii_case(STOPPED),
        }
    }
}

impl Listing {
    pub fn read() -> Result<Self> {
        Self::parse(&answer_of(&mut sbx(LIST))?).context(NOT_A_LISTING)
    }

    fn parse(answer: &str) -> serde_json::Result<Self> {
        let sandboxes: Vec<Listed> = serde_json::from_str(answer)?;
        let sandboxes = sandboxes.into_iter().map(
            |Listed {
                 name,
                 status,
                 state,
             }| {
                let word = [status, state]
                    .into_iter()
                    .find_map(|value| value.as_str().map(ToOwned::to_owned));
                (name, word.map_or(State::Unknown, State::Is))
            },
        );
        Ok(Self(sandboxes.collect()))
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
    command.args(words).env_remove(SSH_AGENT);
    command
}

fn first_line(said: &[u8]) -> String {
    let said = String::from_utf8_lossy(said);
    said.trim().lines().next().unwrap_or_default().to_owned()
}

fn given(command: &mut Command, input: &[u8]) -> io::Result<(Output, io::Result<()>)> {
    let mut child = command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    let written = child
        .stdin
        .take()
        .map_or(Ok(()), |mut stdin| stdin.write_all(input));
    Ok((child.wait_with_output()?, written))
}

fn answer_of(command: &mut Command) -> Result<String> {
    let output = command.output().context("could not start `sbx`")?;
    checked(command, &output)?;
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

async fn answer_apart(mut command: Command, limit: Duration) -> Result<String> {
    command.stdin(Stdio::null()).process_group(0);
    let mut command = process::Command::from(command);
    let Ok(output) = timeout(limit, command.kill_on_drop(true).output()).await else {
        let word = command.as_std().get_args().next().unwrap_or_default();
        bail!(
            "`sbx {}` did not end within {} seconds",
            word.display(),
            limit.as_secs()
        )
    };
    let output = output.context("could not start `sbx`")?;
    checked(command.as_std(), &output)?;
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
    fn a_sandbox_is_missing_only_when_the_listing_does_not_name_it() {
        let listing = Listing::parse(
            r#"[{ "name": "brig-ada", "status": "running", "ports": [] },
                { "name": "brig-grace", "state": "stopped" },
                { "name": "brig-mary", "status": { "phase": 1 } },
                { "name": "brig-joan" }]"#,
        )
        .unwrap();
        let is = |word: &str| State::Is(word.into());
        for (worker, state) in [
            ("ada", is("running")),
            ("grace", is("stopped")),
            ("mary", State::Unknown),
            ("joan", State::Unknown),
            ("ad", State::Missing),
        ] {
            let sandbox = Sandbox::of_worker(worker);
            assert_eq!(sandbox.state(Some(&listing)), state, "{worker}");
            assert_eq!(sandbox.state(None), State::Unknown);
        }
        for (state, may_be_running) in [
            (is("running"), true),
            (is("Stopped"), false),
            (is("starting"), true),
            (State::Unknown, true),
            (State::Missing, false),
        ] {
            assert_eq!(state.may_be_running(), may_be_running, "{state:?}");
        }
        assert!(Listing::parse("No sandboxes found").is_err());
    }

    #[test]
    fn the_version_is_the_word_that_looks_like_one() {
        let answer = "sbx version v0.57.0 9d19048e5ee8fb0c (build 49778848696.1)\n";
        assert_eq!(version_in(answer), Some("v0.57.0"));
        for answer in ["", "sbx version", "sbx version unknown v"] {
            assert_eq!(version_in(answer), None, "{answer:?}");
        }
    }
}
