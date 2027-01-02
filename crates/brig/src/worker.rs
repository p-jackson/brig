use std::ffi::OsString;
use std::io::{self, Write};
use std::path::Path;
use std::process::Command;

use anyhow::{Context, Result, anyhow, bail};
use brig_coordinator::{Paths, VERSION};
use brig_proto::host::{
    self, ConfirmWorkerRequest, FreeWorkerNameRequest, ListWorkersRequest, RegisterWorkerRequest,
    RegisterWorkerResponse, RemoveWorkerRequest, Repository,
};
use clap::Args;
use serde_json::Value;

use crate::claude_settings::{self, Additions};
use crate::client::{CallError, call};
use crate::embedded::{self, Kits};
use crate::github_token;
use crate::origin::{self, Update};
use crate::output::warn;
use crate::repo;
use crate::sbx::{SSH_AGENT, Sandbox, warn_of_another_version};

const NOT_CREATED: &str = "creating the Sandbox failed";
const TOKEN: &str = "BRIG_WORKER_TOKEN";
const URL: &str = "BRIG_COORDINATOR_URL";
const SETTINGS: &str = "/home/agent/.claude/settings.json";
const REPLACE_WITH_INPUT: &str = r#"umask 077 && cat > "$1.brig" && mv "$1.brig" "$1""#;
const HAS_NO_SSH_AGENT: &str =
    r#"[ -z "${SSH_AUTH_SOCK-}" ] && [ ! -S /tmp/sbx-ssh-agent/agent.sock ]"#;
const PERMISSIONS: &str = "the Repository's GitHub token needs these permissions: Contents and Pull \
                           requests, each read and write";
const MAINTENANCE_ENDS_WITH_ITS_COMMAND: [&str; 2] = ["gc.autoDetach", "false"];

#[derive(Args)]
pub struct Add {
    #[arg(long = "repo", value_name = "NAME")]
    #[arg(help = "The Repository it is made for, which never changes")]
    repository: Option<String>,
    #[arg(long, value_name = "WORKER")]
    #[arg(help = "Its name, instead of its Repository's, or research, and a number")]
    name: Option<String>,
    #[arg(long = "kit", value_name = "REF")]
    #[arg(help = "One more kit for its Sandbox, as `sbx` takes it; may be repeated")]
    kits: Vec<String>,
}

struct ForRepository {
    registered: Repository,
    addresses: Vec<String>,
}

struct Ready {
    embedded: Kits,
    from_the_host: FromTheHost,
    repository: Option<ForRepository>,
}

struct FromTheHost {
    user_name: String,
    user_email: String,
    attribution: Option<Value>,
}

impl Ready {
    fn new(paths: &Paths, repository: Option<&str>, own_kits: &[String]) -> Result<Self> {
        let embedded = embedded::kits(paths.data_directory())
            .context("could not unpack the kits")?
            .context(
                "this brig carries no brig-worker to put in a Sandbox: build one that does with \
                 `cargo xtask build`",
            )?;
        warn_of_another_version()?;
        let from_the_host = FromTheHost::read()?;
        let repository = repository
            .map(|name| ForRepository::ready(paths, name))
            .transpose()?;
        let its_kits = repository.iter().flat_map(|made| &made.registered.kits);
        for kit in its_kits.chain(own_kits) {
            refuse_a_missing_kit(kit)?;
        }
        Ok(Self {
            embedded,
            from_the_host,
            repository,
        })
    }

    fn make(self, paths: &Paths, name: Option<String>, kits: Vec<String>) -> Result<String> {
        let repository = self.repository.as_ref();
        let request = RegisterWorkerRequest {
            name,
            brig_worker_version: VERSION.into(),
            kit_hash: self.embedded.brig_worker_hash.clone(),
            repository: repository.map(|made| made.registered.name.clone()),
            kits: kits.clone(),
        };
        let worker = call(paths, async |client| client.register_worker(request).await)?;
        let sandbox = Sandbox::of_worker(&worker.name);
        let making = Making {
            paths,
            worker: &worker,
            sandbox: &sandbox,
            repository,
            from_the_host: &self.from_the_host,
        };
        making
            .provision(&kits_for(repository, self.embedded, kits))
            .with_context(|| format!("could not make the Worker {}", worker.name))?;
        Ok(worker.name)
    }
}

fn say_made(name: &str) -> Result<()> {
    let sandbox = Sandbox::of_worker(name);
    let mut stdout = io::stdout().lock();
    writeln!(
        stdout,
        "Made the Worker {name} in the Sandbox {}",
        sandbox.name()
    )?;
    writeln!(stdout, "Next: brig worker open {name}")?;
    Ok(())
}

pub fn add(paths: &Paths, add: Add) -> Result<()> {
    let kits = repo::kits_from_anywhere(add.kits)?;
    let ready = Ready::new(paths, add.repository.as_deref(), &kits)?;
    say_made(&ready.make(paths, add.name, kits)?)
}

pub fn remove(paths: &Paths, name: &str, is_forced: bool) -> Result<()> {
    take_away(paths, name, is_forced, "remove")?;
    writeln!(io::stdout(), "Removed the Worker {name}")?;
    Ok(())
}

pub fn recreate(paths: &Paths, name: &str, is_forced: bool) -> Result<()> {
    let worker =
        find(paths, name)?.with_context(|| format!("there is no Worker named `{name}`"))?;
    let repository = worker.repository.as_deref();
    let kits = worker.kits.map(|kits| kits.kits);
    let is_sure_of_kits = kits.is_some();
    let kits = kits.unwrap_or_default();
    let ready = Ready::new(paths, repository, &kits)?;
    if !is_sure_of_kits {
        let add = command_that_adds(name, repository, &[]);
        warn(&format!(
            "the Worker {name} is from before Brig kept the kits given to `brig worker add`, so it \
             is made again without any: if it had some, run `brig worker remove {name}` and then \
             `{add}` with a `--kit` for each"
        ));
    }
    take_away(paths, name, is_forced, "recreate")?;
    let add = command_that_adds(name, repository, &kits);
    let made = ready.make(paths, Some(name.into()), kits);
    say_made(&made.map_err(|error| {
        let advice = match find(paths, name) {
            Ok(None) => format!("only `{add}` makes it again"),
            Ok(Some(_)) => format!("`brig worker recreate {name}` tries again to make a new one"),
            Err(_) => format!(
                "what makes a new one is `brig worker recreate {name}` when `brig worker list` \
                 still shows it, and `{add}` when it does not"
            ),
        };
        error.context(format!("the old Worker {name} is gone, and {advice}"))
    })?)
}

fn find(paths: &Paths, name: &str) -> Result<Option<host::Worker>, CallError> {
    let known = call(paths, async |client| {
        client.list_workers(ListWorkersRequest {}).await
    })?;
    let mut known = known.workers.into_iter();
    Ok(known.find(|worker| worker.name == name))
}

fn take_away(paths: &Paths, name: &str, is_forced: bool, command: &str) -> Result<()> {
    let sandbox = Sandbox::of_worker(name);
    let request = RemoveWorkerRequest {
        name: name.into(),
        is_forced,
        id: None,
    };
    let removed = call(paths, async |client| client.remove_worker(request).await)?;
    if !clean_up(&sandbox, removed.checkout.as_deref()) {
        bail!(
            "the Worker {name} is removed, but not all that it left behind is: run \
             `brig worker {command} {name}` again to finish, which frees its name"
        );
    }
    free_name(paths, removed.id)
        .with_context(|| format!("the Worker {name} is removed, but its name is not free yet"))
}

fn command_that_adds(name: &str, repository: Option<&str>, kits: &[String]) -> String {
    let words = ["brig", "worker", "add"].into_iter();
    let repository = repository.into_iter().flat_map(|name| ["--repo", name]);
    let kits = kits.iter().flat_map(|kit| ["--kit", kit]);
    words
        .chain(repository)
        .chain(["--name", name])
        .chain(kits)
        .map(in_shell_quotes)
        .collect::<Vec<_>>()
        .join(" ")
}

fn in_shell_quotes(word: &str) -> String {
    let is_plain = |letter: char| letter.is_ascii_alphanumeric() || "-_./:@+=,%".contains(letter);
    if word.chars().all(is_plain) {
        word.to_owned()
    } else {
        format!("'{}'", word.replace('\'', r"'\''"))
    }
}

enum Undone {
    Registration,
    GoneAlready,
    Nothing,
}

struct Making<'a> {
    paths: &'a Paths,
    worker: &'a RegisterWorkerResponse,
    sandbox: &'a Sandbox,
    repository: Option<&'a ForRepository>,
    from_the_host: &'a FromTheHost,
}

impl Making<'_> {
    fn provision(&self, kits: &[OsString]) -> Result<()> {
        let Self { paths, worker, .. } = *self;
        let sandbox = self.sandbox;
        let checkout = self.checkout();
        let url = format!("http://host.docker.internal:{}", worker.port);
        let token = (TOKEN, worker.token.as_str());
        if let Err(error) = refuse_a_taken_name(sandbox) {
            undo(paths, worker, || true);
            return Err(error.context(NOT_CREATED));
        }
        if let Err(error) = sandbox.create(kits, &[(URL, &url)], token, checkout) {
            let clean_up = || clean_up_what_was_created(sandbox, checkout, token);
            match undo(paths, worker, clean_up) {
                Undone::Registration => {}
                Undone::GoneAlready | Undone::Nothing => {
                    clean_up();
                }
            }
            return Err(error.context(NOT_CREATED));
        }
        if let Err(error) = self.set_up(&url) {
            match undo(paths, worker, || clean_up(sandbox, checkout)) {
                Undone::Registration => {}
                Undone::GoneAlready => {
                    clean_up_what_was_created(sandbox, checkout, token);
                }
                Undone::Nothing => {
                    clean_up(sandbox, checkout);
                }
            }
            return Err(error);
        }
        if let Err(error) = confirm(paths, &worker.name) {
            match undo(paths, worker, || clean_up(sandbox, checkout)) {
                Undone::Registration => {}
                Undone::GoneAlready => {
                    clean_up_what_was_created(sandbox, checkout, token);
                }
                Undone::Nothing => {
                    let name = sandbox.name();
                    warn(&format!(
                        "the Sandbox {name} is left as it is, because the Worker may be live"
                    ));
                }
            }
            return Err(anyhow::Error::from(error).context("confirming the Worker failed"));
        }
        Ok(())
    }

    fn checkout(&self) -> Option<&str> {
        self.repository.map(|made| made.registered.path.as_str())
    }

    fn set_up(&self, url: &str) -> Result<()> {
        let sandbox = self.sandbox;
        sandbox
            .allow_network(&format!("localhost:{}", self.worker.port))
            .context("adding the network rule failed")?;
        let registered = self.repository.map(|made| &made.registered);
        if let Some(command) = registered.and_then(github_token::command_of) {
            sandbox
                .set_github_token(command)
                .context("setting the Repository's GitHub token on the Sandbox failed")?;
        }
        self.set_up_git()
            .context("setting up git in the Sandbox failed")?;
        let additions = Additions {
            attribution: self.from_the_host.attribution.as_ref(),
            coordinator_url: url,
            token: &self.worker.token,
        };
        write_claude_settings(sandbox, &additions)
            .context("writing the Sandbox's Claude settings failed")?;
        if let Some(registered) = registered {
            self.run_setup_script(registered)
                .context("the Repository's setup script failed")?;
        }
        self.check_itself().context("the self-check failed")
    }

    fn set_up_git(&self) -> Result<()> {
        let FromTheHost {
            user_name,
            user_email,
            ..
        } = self.from_the_host;
        let set = |words: &[&str]| {
            let words = [&["git", "config", "--global"], words].concat();
            self.sandbox.run(&words).map(drop)
        };
        set(&["user.name", user_name])?;
        set(&["user.email", user_email])?;
        let Some(made) = self.repository else {
            return Ok(());
        };
        set(&["rerere.enabled", "true"])?;
        set(&MAINTENANCE_ENDS_WITH_ITS_COMMAND)?;
        if let Some(github) = &made.registered.github {
            for (key, address) in origin::rewrites_to_https(github, &made.addresses) {
                set(&["--add", &key, &address])?;
            }
        }
        Ok(())
    }

    fn run_setup_script(&self, registered: &Repository) -> Result<()> {
        let Some(script) = &registered.setup_script else {
            return Ok(());
        };
        let status = Command::new(script)
            .env("BRIG_WORKER_NAME", &self.worker.name)
            .env("BRIG_SANDBOX_NAME", self.sandbox.name())
            .env("BRIG_REPOSITORY_NAME", &registered.name)
            .env("BRIG_CLONE_PATH", &registered.path)
            .env_remove(SSH_AGENT)
            .stdout(io::stderr())
            .status()
            .with_context(|| format!("could not start {script}"))?;
        if status.success() {
            Ok(())
        } else {
            bail!("{script} ended with {status}")
        }
    }

    fn check_itself(&self) -> Result<()> {
        let sandbox = self.sandbox;
        sandbox
            .run(&["brig-worker", "hello"])
            .context("the Sandbox cannot reach the Coordinator as this Worker")?;
        sandbox
            .run(&["sh", "-c", HAS_NO_SSH_AGENT])
            .context("there may be an SSH agent in the Sandbox")?;
        let Some(ForRepository { registered, .. }) = self.repository else {
            return Ok(());
        };
        if github_token::command_of(registered).is_some() {
            sandbox
                .run(&["git", "-C", &registered.path, "ls-remote", "origin", "HEAD"])
                .map_err(|error| anyhow!("{error:#}\n{PERMISSIONS}"))
                .context("the Sandbox cannot read `origin`")?;
        }
        Ok(())
    }
}

fn kits_for(
    repository: Option<&ForRepository>,
    embedded: Kits,
    more: Vec<String>,
) -> Vec<OsString> {
    let mut kits = vec![embedded.brig_worker.into_os_string()];
    if let Some(made) = repository {
        kits.push(embedded.gh_stack.into_os_string());
        kits.extend(made.registered.kits.iter().map(OsString::from));
    }
    kits.extend(more.into_iter().map(OsString::from));
    kits
}

fn confirm(paths: &Paths, worker: &str) -> Result<(), CallError> {
    let ask = || {
        let name = worker.to_owned();
        let request = ConfirmWorkerRequest { name };
        call(paths, async |client| client.confirm_worker(request).await)
    };
    match ask() {
        Err(CallError::NotReachable(_)) => ask(),
        answered => answered,
    }
    .map(|_| ())
}

fn refuse_a_missing_kit(kit: &str) -> Result<()> {
    let path = Path::new(kit);
    if path.is_absolute()
        && !path
            .try_exists()
            .with_context(|| format!("could not look for the kit {kit}"))?
    {
        bail!("there is no kit at {kit}")
    }
    Ok(())
}

fn refuse_a_taken_name(sandbox: &Sandbox) -> Result<()> {
    if sandbox.exists()? {
        bail!(
            "there is already one named {}, which is left as it is: remove it, or give the Worker \
             another name with `--name`",
            sandbox.name()
        )
    }
    Ok(())
}

fn write_claude_settings(sandbox: &Sandbox, additions: &Additions) -> Result<()> {
    let settings = sandbox.run(&["cat", SETTINGS])?;
    let merged = claude_settings::merge(&settings, additions)
        .with_context(|| format!("could not add to {SETTINGS}"))?;
    let replace = ["sh", "-c", REPLACE_WITH_INPUT, "sh", SETTINGS];
    sandbox.run_with_input(&replace, merged.as_bytes())
}

fn undo(paths: &Paths, worker: &RegisterWorkerResponse, clean_up: impl FnOnce() -> bool) -> Undone {
    let RegisterWorkerResponse { name, id, .. } = worker;
    let request = RemoveWorkerRequest {
        name: name.clone(),
        is_forced: false,
        id: Some(*id),
    };
    match call(paths, async |client| client.remove_worker(request).await) {
        Ok(_) => {
            if clean_up()
                && let Err(error) = free_name(paths, *id)
            {
                warn(&format!("the name {name} may not be free yet: {error}"));
            }
            Undone::Registration
        }
        Err(CallError::NotFound(_)) => Undone::GoneAlready,
        Err(error) => {
            warn(&format!(
                "the Worker {name} may still be registered, because it could not be removed: \
                 {error}"
            ));
            Undone::Nothing
        }
    }
}

fn free_name(paths: &Paths, id: i64) -> Result<(), CallError> {
    let request = FreeWorkerNameRequest { id };
    call(paths, async |client| client.free_worker_name(request).await).map(|_| ())
}

fn clean_up_what_was_created(
    sandbox: &Sandbox,
    checkout: Option<&str>,
    token: (&str, &str),
) -> bool {
    let name = sandbox.name();
    match sandbox.exists() {
        Ok(false) => return delete_leftover_refs(sandbox, checkout),
        Ok(true) if sandbox.holds(token) => return clean_up(sandbox, checkout),
        Ok(true) => warn(&format!(
            "there is a Sandbox {name} that may not be this Worker's, and it is left as it is: \
             if nothing needs it, remove it with `sbx rm --force {name}`"
        )),
        Err(error) => warn(&format!(
            "could not tell whether a Sandbox {name} was left behind: {error:#}"
        )),
    }
    true
}

fn clean_up(sandbox: &Sandbox, checkout: Option<&str>) -> bool {
    let is_sandbox_gone = remove_sandbox(sandbox);
    let are_refs_gone = delete_leftover_refs(sandbox, checkout);
    is_sandbox_gone && are_refs_gone
}

fn remove_sandbox(sandbox: &Sandbox) -> bool {
    let removed = sandbox
        .exists()
        .and_then(|exists| if exists { sandbox.remove() } else { Ok(()) });
    if let Err(error) = &removed {
        let name = sandbox.name();
        warn(&format!(
            "could not remove the Sandbox {name}: remove it with `sbx rm --force {name}`: {error:#}"
        ));
    }
    removed.is_ok()
}

fn delete_leftover_refs(sandbox: &Sandbox, checkout: Option<&str>) -> bool {
    let Some(checkout) = checkout else {
        return true;
    };
    let deleted = sandbox.delete_leftover_refs(Path::new(checkout));
    if let Err(error) = &deleted {
        let name = sandbox.name();
        warn(&format!(
            "could not delete the refs under refs/sandboxes/{name}/ in {checkout}: {error:#}"
        ));
    }
    deleted.is_ok()
}

impl ForRepository {
    fn ready(paths: &Paths, name: &str) -> Result<Self> {
        repo::check_checkout(paths, name)?;
        let registered = repo::registered(paths, name)?;
        let checkout = Path::new(&registered.path);
        let check = || Ok(repo::check_checkout(paths, name)?);
        if let Update::LeftAsItWas(error) = origin::bring_up_to_date(checkout, check)? {
            warn(&format!(
                "the Worker starts from what the checkout of {name} holds already, because it \
                 could not be brought up to date: {error:#}"
            ));
        }
        let addresses = origin::addresses(checkout)?;
        Ok(Self {
            registered,
            addresses,
        })
    }
}

impl FromTheHost {
    fn read() -> Result<Self> {
        Ok(Self {
            user_name: git_setting("user.name")?,
            user_email: git_setting("user.email")?,
            attribution: claude_settings::attribution_of_the_operator()?,
        })
    }
}

fn git_setting(key: &str) -> Result<String> {
    let output = Command::new("git")
        .args(["config", "--get", key])
        .current_dir("/")
        .output()
        .context("could not start `git`")?;
    let value = String::from_utf8_lossy(&output.stdout).trim().to_owned();
    if value.is_empty() {
        bail!(
            "git has no `{key}` to give the Worker: set it with `git config --global {key} <value>`"
        );
    }
    Ok(value)
}

#[cfg(test)]
mod tests {
    use std::fs;

    use brig_testkit::fixture_checkout;

    use super::*;

    #[test]
    fn the_command_that_adds_a_worker_again_is_safe_to_paste() {
        let least = command_that_adds("ada", None, &[]);
        assert_eq!(least, "brig worker add --name ada");
        let kits = ["org/one:1", "/srv/ada's kit", "$(id)"].map(String::from);
        assert_eq!(
            command_that_adds("ada", Some("web"), &kits),
            r"brig worker add --repo web --name ada --kit org/one:1 --kit '/srv/ada'\''s kit' --kit '$(id)'"
        );
    }

    #[test]
    fn a_commit_in_a_sandbox_is_told_to_wait_for_its_maintenance() {
        let directory = tempfile::tempdir().unwrap();
        fixture_checkout(directory.path(), "nowhere").unwrap();
        let trace = directory.path().join("trace");
        let run = |arguments: &[&str]| {
            let status = Command::new("git")
                .current_dir(directory.path())
                .args(arguments)
                .env("GIT_CONFIG_GLOBAL", directory.path().join("settings"))
                .env("GIT_CONFIG_NOSYSTEM", "1")
                .env("GIT_TRACE", &trace)
                .status();
            assert!(status.unwrap().success(), "{arguments:?}");
        };
        for setting in [
            ["user.name", "Ada"],
            ["user.email", "ada@example.com"],
            MAINTENANCE_ENDS_WITH_ITS_COMMAND,
        ] {
            run(&[&["config", "--global"], &setting[..]].concat());
        }
        run(&["commit", "--quiet", "--allow-empty", "--message", "Empty"]);
        let trace = fs::read_to_string(trace).unwrap();
        let told: Vec<_> = trace
            .lines()
            .filter(|line| line.contains("run_command: git maintenance run --auto"))
            .collect();
        assert!(!told.is_empty(), "{trace}");
        let waits = |line: &&str| line.ends_with(" --no-detach");
        assert!(told.iter().all(waits), "{told:?}");
    }
}
