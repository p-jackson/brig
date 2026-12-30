use std::ffi::{OsStr, OsString};
use std::io::{self, Write};
use std::iter;
use std::path::Path;
use std::process::Command;

use anyhow::{Context, Result, bail};
use brig_coordinator::{Paths, VERSION};
use brig_proto::host::{
    ConfirmWorkerRequest, FreeWorkerNameRequest, RegisterWorkerRequest, RegisterWorkerResponse,
    RemoveWorkerRequest,
};
use clap::Args;
use serde_json::Value;

use crate::claude_settings::{self, Additions};
use crate::client::{CallError, call};
use crate::embedded::{self, Kit};
use crate::output::warn;
use crate::sbx::{Sandbox, warn_of_another_version};

const NOT_CREATED: &str = "creating the Sandbox failed";
const TOKEN: &str = "BRIG_WORKER_TOKEN";
const URL: &str = "BRIG_COORDINATOR_URL";
const SETTINGS: &str = "/home/agent/.claude/settings.json";
const REPLACE_WITH_INPUT: &str = r#"umask 077 && cat > "$1.brig" && mv "$1.brig" "$1""#;
const HAS_NO_SSH_AGENT: &str =
    r#"[ -z "${SSH_AUTH_SOCK-}" ] && [ ! -S /tmp/sbx-ssh-agent/agent.sock ]"#;

#[derive(Args)]
pub struct Add {
    #[arg(long, value_name = "WORKER")]
    #[arg(help = "Its name, instead of research- and a number")]
    name: Option<String>,
    #[arg(long = "kit", value_name = "REF")]
    #[arg(help = "One more kit for its Sandbox, handed to sbx as it is; may be repeated")]
    kits: Vec<OsString>,
}

struct FromTheHost {
    user_name: String,
    user_email: String,
    attribution: Option<Value>,
}

pub fn add(paths: &Paths, Add { name, kits }: Add) -> Result<()> {
    let kit = embedded::brig_worker_kit(paths.data_directory())
        .context("could not unpack the brig-worker kit")?
        .context(
            "this brig carries no brig-worker to put in a Sandbox: build one that does with \
             `cargo xtask build`",
        )?;
    warn_of_another_version()?;
    let from_the_host = FromTheHost::read()?;
    let request = RegisterWorkerRequest {
        name,
        brig_worker_version: VERSION.into(),
        kit_hash: kit.hash.clone(),
    };
    let worker = call(paths, async |client| client.register_worker(request).await)?;
    let sandbox = Sandbox::of_worker(&worker.name);
    provision(paths, &worker, &sandbox, &kit, &kits, &from_the_host)
        .with_context(|| format!("could not make the Worker {}", worker.name))?;
    let mut stdout = io::stdout().lock();
    writeln!(
        stdout,
        "Made the Worker {} in the Sandbox {}",
        worker.name,
        sandbox.name()
    )?;
    writeln!(stdout, "Next: brig worker open {}", worker.name)?;
    Ok(())
}

pub fn remove(paths: &Paths, name: &str, is_forced: bool) -> Result<()> {
    let sandbox = Sandbox::of_worker(name);
    let request = RemoveWorkerRequest {
        name: name.into(),
        is_forced,
        id: None,
    };
    let removed = call(paths, async |client| client.remove_worker(request).await)?;
    let is_sandbox_gone = remove_sandbox(&sandbox);
    let checkout = removed.checkout.as_deref();
    let are_refs_gone = checkout.is_none_or(|checkout| delete_leftover_refs(&sandbox, checkout));
    if !(is_sandbox_gone && are_refs_gone) {
        bail!(
            "the Worker {name} is removed, but not all that it left behind is: run \
             `brig worker remove {name}` again to finish, which frees its name"
        );
    }
    free_name(paths, removed.id)
        .with_context(|| format!("the Worker {name} is removed, but its name is not free yet"))?;
    writeln!(io::stdout(), "Removed the Worker {name}")?;
    Ok(())
}

enum Undone {
    Registration,
    GoneAlready,
    Nothing,
}

fn provision(
    paths: &Paths,
    worker: &RegisterWorkerResponse,
    sandbox: &Sandbox,
    kit: &Kit,
    more_kits: &[OsString],
    from_the_host: &FromTheHost,
) -> Result<()> {
    let url = format!("http://host.docker.internal:{}", worker.port);
    let token = (TOKEN, worker.token.as_str());
    let kits = iter::once(kit.path.as_os_str()).chain(more_kits.iter().map(OsStr::new));
    if let Err(error) = refuse_a_taken_name(sandbox) {
        undo(paths, worker, || true);
        return Err(error.context(NOT_CREATED));
    }
    if let Err(error) = sandbox.create(kits, &[(URL, &url)], token) {
        match undo(paths, worker, || remove_what_was_created(sandbox, token)) {
            Undone::Registration => {}
            Undone::GoneAlready | Undone::Nothing => {
                remove_what_was_created(sandbox, token);
            }
        }
        return Err(error.context(NOT_CREATED));
    }
    if let Err(error) = set_up(worker, sandbox, &url, from_the_host) {
        match undo(paths, worker, || remove_sandbox(sandbox)) {
            Undone::Registration => {}
            Undone::GoneAlready => {
                remove_what_was_created(sandbox, token);
            }
            Undone::Nothing => {
                remove_sandbox(sandbox);
            }
        }
        return Err(error);
    }
    if let Err(error) = confirm(paths, &worker.name) {
        match undo(paths, worker, || remove_sandbox(sandbox)) {
            Undone::Registration => {}
            Undone::GoneAlready => {
                remove_what_was_created(sandbox, token);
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

fn set_up(
    worker: &RegisterWorkerResponse,
    sandbox: &Sandbox,
    url: &str,
    from_the_host: &FromTheHost,
) -> Result<()> {
    sandbox
        .allow_network(&format!("localhost:{}", worker.port))
        .context("adding the network rule failed")?;
    for (key, value) in [
        ("user.name", &from_the_host.user_name),
        ("user.email", &from_the_host.user_email),
    ] {
        sandbox
            .run(&["git", "config", "--global", key, value])
            .context("setting up git in the Sandbox failed")?;
    }
    let additions = Additions {
        attribution: from_the_host.attribution.as_ref(),
        coordinator_url: url,
        token: &worker.token,
    };
    write_claude_settings(sandbox, &additions)
        .context("writing the Sandbox's Claude settings failed")?;
    sandbox.run(&["brig-worker", "hello"]).context(
        "the self-check failed: the Sandbox cannot reach the Coordinator as this Worker",
    )?;
    sandbox
        .run(&["sh", "-c", HAS_NO_SSH_AGENT])
        .context("the self-check failed: there may be an SSH agent in the Sandbox")?;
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

fn remove_what_was_created(sandbox: &Sandbox, token: (&str, &str)) -> bool {
    let name = sandbox.name();
    match sandbox.exists() {
        Ok(false) => {}
        Ok(true) if sandbox.holds(token) => return remove_sandbox(sandbox),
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

fn delete_leftover_refs(sandbox: &Sandbox, checkout: &str) -> bool {
    let deleted = sandbox.delete_leftover_refs(Path::new(checkout));
    if let Err(error) = &deleted {
        let name = sandbox.name();
        warn(&format!(
            "could not delete the refs under refs/sandboxes/{name}/ in {checkout}: {error:#}"
        ));
    }
    deleted.is_ok()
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
