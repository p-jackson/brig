use std::cell::Cell;
use std::fs::{self, File};
use std::path::PathBuf;
use std::thread::sleep;
use std::time::Duration;

use anyhow::{Context, Result};
use brig_testkit::{
    Answer, BrigHome, CallingWorker, LiveWorker, RunningCoordinator, SbxStandIn, Signal,
    a_sandbox_commits, commit, git, head, worker_holding_a_pull_request_task,
};
use rustix::process::{Pid, test_kill_process};
use tokio::runtime::Runtime;

use crate::new_home;
use crate::worker::saying;
use crate::worker_open::{LS, Open, open_worker, wait_until};

const WARNING: &str = "warning: could not fetch the default branch of `origin`, so the Coordinator \
                       may ask you to review a Change only because it does not know the base: ";

const REASON: &str = "no such luck fatal: Could not read from remote repository. Please make sure \
                      you have the correct access rights and the repository exists.";

struct MovingOrigin {
    home: BrigHome,
    checkout: PathBuf,
    sandbox: PathBuf,
    upstream: PathBuf,
    worker: LiveWorker,
    has_built: Cell<Option<i64>>,
    coordinator: RunningCoordinator,
}

impl MovingOrigin {
    fn new() -> Result<Self> {
        let home = new_home()?;
        let worker = worker_holding_a_pull_request_task(home.paths())?;
        let checkout = home.path().join("checkouts/brig");
        let sandboxes = home.path().join("sandboxes");
        a_sandbox_commits(&checkout, &sandboxes, &worker.name)?;
        let upstream = home.path().join("upstream");
        let (from, to) = (checkout.to_str(), upstream.to_str());
        let (from, to) = (from.context("no text")?, to.context("no text")?);
        git(home.path(), ["clone", "--quiet", "--bare", from, to])?;
        git(&checkout, ["remote", "set-url", "origin", to])?;
        Ok(Self {
            sandbox: sandboxes.join(&worker.name),
            coordinator: home.start_coordinator()?,
            home,
            checkout,
            upstream,
            worker,
            has_built: Cell::new(None),
        })
    }

    fn is_opened(&self, stand_in: &SbxStandIn, more: &[&str]) -> Result<Open> {
        let listing = r#"[{ "name": "brig-brig-1", "status": "stopped" }]"#;
        stand_in.expect(LS, &saying(listing))?;
        Open::spawn(open_worker(&self.home, stand_in, &self.worker.name).args(more))
    }

    fn with_a_session(&self, stand_in: &SbxStandIn) -> Result<Open> {
        let session = Answer {
            status: 1,
            lasts_until_let_go: true,
            ..Answer::default()
        };
        stand_in.expect(["run"], &session)?;
        let open = self.is_opened(stand_in, &[])?;
        wait_until("a Session runs", || Ok(stand_in.calls()?.len() > 1))?;
        Ok(open)
    }

    fn builds_from_a_newer_one(&self, task: i64, file: &str) -> Result<String> {
        git(
            &self.sandbox,
            ["checkout", "--quiet", "--detach", "origin/main"],
        )?;
        let newer = commit(&self.sandbox, &[(file, "newer\n")])?;
        let upstream = self.upstream.to_str().context("no text")?;
        let to = [
            "push",
            "--quiet",
            "--force",
            upstream,
            "HEAD:refs/heads/main",
        ];
        git(&self.sandbox, to)?;
        let built = commit(&self.sandbox, &[("built", file)])?;
        let has_built = self.has_built.replace(Some(task));
        Runtime::new()?.block_on(async {
            let mut worker = CallingWorker::connect(&self.worker).await?;
            if has_built == Some(task) {
                return worker.builds_again(task, &newer, &built).await;
            }
            if task == 1 {
                worker.starts(task).await?;
            } else {
                assert_eq!(worker.takes_a_task().await?, task);
            }
            worker.builds(task, &newer, &built).await
        })?;
        Ok(newer)
    }

    fn has_another_task_instead(&self) {
        self.home.brig(["task", "cancel", "1"]).assert().code(0);
        self.home
            .brig(["task", "add", "--project", "web", "--kind", "pull-request"])
            .args(["--repo", "brig", "--title", "Next", "--description", "- It"])
            .assert()
            .code(0);
    }

    fn has_its_coordinator_end_with(self, signal: Signal) -> Result<Self> {
        self.coordinator.stop(signal)?;
        Ok(Self {
            coordinator: self.home.start_coordinator()?,
            ..self
        })
    }

    fn knows(&self, newest: &str) -> bool {
        let hidden = self.checkout.join(".git/refs/brig/origin/default");
        fs::read_to_string(hidden).unwrap_or_default().trim_end() == newest
    }

    fn of_the_operator(&self) -> Result<[String; 4]> {
        let read = |name: &str| fs::read_to_string(self.checkout.join(".git").join(name));
        assert!(!self.checkout.join(".git/FETCH_HEAD").exists());
        assert!(!self.checkout.join("newer").exists());
        Ok([
            read("config")?,
            read("HEAD")?,
            read("refs/remotes/origin/main")?,
            head(&self.checkout)?,
        ])
    }

    fn answers_with(&self, script: &str) -> Result<PathBuf> {
        let asked = self.home.path().join("asked");
        let script = script.replace("ASKED", &format!("'{}'", asked.display()));
        git(
            &self.checkout,
            ["config", "remote.origin.uploadpack", &script],
        )?;
        Ok(asked)
    }

    fn has_failed(&self) -> Result<PathBuf> {
        let asked = self.answers_with("touch ASKED; echo no such luck >&2; false")?;
        self.builds_from_a_newer_one(1, "newer")?;
        wait_until("origin is asked", || Ok(asked.exists()))?;
        let objects = File::open(self.checkout.join(".git/objects"))?;
        wait_until("the fetch is over", || Ok(objects.try_lock().is_ok()))?;
        Ok(asked)
    }
}

#[test]
fn a_base_that_could_not_be_checked_has_origin_fetched_for_each_task_of_a_session() {
    let of = MovingOrigin::new().unwrap();
    let before = of.of_the_operator().unwrap();
    let stand_in = SbxStandIn::new().unwrap();
    let open = of.with_a_session(&stand_in).unwrap();
    assert!(!of.checkout.join(".git/refs/brig").exists());
    let newer = of.builds_from_a_newer_one(1, "newer").unwrap();
    wait_until("origin is fetched", || Ok(of.knows(&newer))).unwrap();
    of.has_another_task_instead();
    let newest = of.builds_from_a_newer_one(2, "newest").unwrap();
    wait_until("origin is fetched again", || Ok(of.knows(&newest))).unwrap();
    stand_in.let_go().unwrap();
    open.assert_ends(0, "", "").unwrap();
    assert_eq!(of.of_the_operator().unwrap(), before);
}

#[test]
fn a_task_has_origin_fetched_three_times_and_the_next_one_has_its_own() {
    let of = MovingOrigin::new().unwrap();
    let asked = of
        .answers_with("echo asked >> ASKED; git upload-pack")
        .unwrap();
    let times = || {
        fs::read_to_string(&asked)
            .unwrap_or_default()
            .lines()
            .count()
    };
    let stand_in = SbxStandIn::new().unwrap();
    let open = of.with_a_session(&stand_in).unwrap();
    for file in ["one", "two", "three"] {
        let newer = of.builds_from_a_newer_one(1, file).unwrap();
        wait_until("origin is fetched", || Ok(of.knows(&newer))).unwrap();
    }
    assert_eq!(times(), 3);
    of.builds_from_a_newer_one(1, "four").unwrap();
    sleep(Duration::from_millis(500));
    of.has_another_task_instead();
    let newest = of.builds_from_a_newer_one(2, "newest").unwrap();
    wait_until("origin is fetched again", || Ok(of.knows(&newest))).unwrap();
    assert_eq!(times(), 4);
    stand_in.let_go().unwrap();
    open.assert_ends(0, "", "").unwrap();
}

#[test]
fn a_coordinator_that_was_gone_is_asked_again_and_no_base_is_fetched_twice() {
    let mut of = MovingOrigin::new().unwrap();
    let asked = of
        .answers_with("echo asked >> ASKED; git upload-pack")
        .unwrap();
    let times = || {
        fs::read_to_string(&asked)
            .unwrap_or_default()
            .lines()
            .count()
    };
    let stand_in = SbxStandIn::new().unwrap();
    let open = of.with_a_session(&stand_in).unwrap();
    let newer = of.builds_from_a_newer_one(1, "newer").unwrap();
    wait_until("origin is fetched", || Ok(of.knows(&newer))).unwrap();
    for (signal, file) in [(Signal::KILL, "killed"), (Signal::TERM, "stopped")] {
        let before = times();
        of = of.has_its_coordinator_end_with(signal).unwrap();
        sleep(Duration::from_millis(1_500));
        assert_eq!(times(), before);
        let newest = of.builds_from_a_newer_one(1, file).unwrap();
        wait_until("origin is fetched again", || Ok(of.knows(&newest))).unwrap();
        assert_eq!(times(), before + 1);
    }
    stand_in.let_go().unwrap();
    open.assert_ends(0, "", "").unwrap();
}

#[test]
fn a_loop_fetches_origin_in_each_session() {
    let of = MovingOrigin::new().unwrap();
    let stand_in = SbxStandIn::new().unwrap();
    let pkill = ["exec", "brig-brig-1", "pkill", "-TERM", "-x", "claude"];
    for _ in 0..2 {
        let session = Answer {
            status: 1,
            lasts_until_let_go: true,
            ..Answer::default()
        };
        stand_in.expect(["run"], &session).unwrap();
        stand_in.expect(pkill, &Answer::default()).unwrap();
        stand_in
            .expect(["stop", "brig-brig-1"], &Answer::default())
            .unwrap();
    }
    let open = of.is_opened(&stand_in, &["--loop"]).unwrap();
    let newer = of.builds_from_a_newer_one(1, "newer").unwrap();
    wait_until("origin is fetched", || Ok(of.knows(&newer))).unwrap();
    of.has_another_task_instead();
    let newest = of.builds_from_a_newer_one(2, "newest").unwrap();
    wait_until("origin is fetched again", || Ok(of.knows(&newest))).unwrap();
    open.signal_all(Signal::TERM).unwrap();
    let ended = open.ended().unwrap();
    assert_eq!(ended.status.code(), Some(143));
    assert_eq!(String::from_utf8_lossy(&ended.stderr), "");
}

#[test]
fn an_origin_that_cannot_be_fetched_is_told_after_the_session() {
    let of = MovingOrigin::new().unwrap();
    let stand_in = SbxStandIn::new().unwrap();
    let open = of.with_a_session(&stand_in).unwrap();
    of.has_failed().unwrap();
    stand_in.let_go().unwrap();
    let output = open.ended().unwrap();
    assert_eq!(output.status.code(), Some(0));
    let said = String::from_utf8_lossy(&output.stderr);
    assert_eq!(said, format!("{WARNING}{REASON}\n"));
}

#[test]
fn an_origin_that_cannot_be_fetched_is_told_when_brig_ends_the_session_too() {
    let of = MovingOrigin::new().unwrap();
    let stand_in = SbxStandIn::new().unwrap();
    for call in [
        &["exec", "brig-brig-1", "pkill", "-TERM", "-x", "claude"][..],
        &["stop", "brig-brig-1"],
    ] {
        stand_in.expect(call, &Answer::default()).unwrap();
    }
    let open = of.with_a_session(&stand_in).unwrap();
    of.has_failed().unwrap();
    open.signal_all(Signal::HUP).unwrap();
    let output = open.ended().unwrap();
    assert_eq!(output.status.code(), Some(129));
    let said = String::from_utf8_lossy(&output.stderr);
    assert_eq!(said, format!("{WARNING}{REASON}\n"));
}

#[test]
fn a_fetch_that_hangs_holds_no_session_up_and_ends_with_it() {
    let of = MovingOrigin::new().unwrap();
    let asked = of
        .answers_with("echo $$ > ASKED; exec sleep 1000;")
        .unwrap();
    let stand_in = SbxStandIn::new().unwrap();
    let open = of.with_a_session(&stand_in).unwrap();
    of.builds_from_a_newer_one(1, "newer").unwrap();
    let asking = || fs::read_to_string(&asked).unwrap_or_default();
    wait_until("origin is asked", || Ok(asking().ends_with('\n'))).unwrap();
    let process = Pid::from_raw(asking().trim_end().parse().unwrap()).unwrap();
    test_kill_process(process).unwrap();
    stand_in.let_go().unwrap();
    open.assert_ends(0, "", "").unwrap();
    let is_gone = || Ok(test_kill_process(process).is_err());
    wait_until("what the fetch started is gone", is_gone).unwrap();
}
