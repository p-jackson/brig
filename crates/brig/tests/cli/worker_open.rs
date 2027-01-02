use std::ffi::OsStr;
use std::fs::{self, File};
use std::io::Read;
use std::os::unix::process::CommandExt;
use std::process::{Child, Command, Output, Stdio};
use std::thread::sleep;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, ensure};
use brig_testkit::{
    Answer, BrigHome, SbxStandIn, Signal, apart_from_the_desktop, live_workers_with_no_repository,
    one_pending_worker,
};
use rustix::fs::{Mode, OFlags, open};
use rustix::io::{FdFlags, fcntl_setfd};
use rustix::process::{Pid, kill_process, kill_process_group};
use rustix::pty::{OpenptFlags, grantpt, openpt, ptsname, unlockpt};
use tempfile::NamedTempFile;

use crate::new_home;
use crate::worker::{failing, home_with_a_held_task, saying, words, worker};

const PATIENCE: Duration = Duration::from_secs(20);
const RUN: &[&str] = &["run", "--name", "brig-ada"];
pub const LS: &[&str] = &["ls", "--json"];
pub const PKILL: &[&str] = &["exec", "brig-ada", "pkill", "-TERM", "-x", "claude"];
pub const STOP: &[&str] = &["stop", "brig-ada"];

pub fn wait_until(what: &str, mut is_so: impl FnMut() -> Result<bool>) -> Result<()> {
    let deadline = Instant::now() + PATIENCE;
    while !is_so()? {
        ensure!(Instant::now() < deadline, "waited in vain until {what}");
        sleep(Duration::from_millis(10));
    }
    Ok(())
}

pub fn open_ada(home: &BrigHome, stand_in: &SbxStandIn) -> Command {
    open_worker(home, stand_in, "ada")
}

pub fn open_worker(home: &BrigHome, stand_in: &SbxStandIn, name: &str) -> Command {
    let mut command = apart_from_the_desktop(env!("CARGO_BIN_EXE_brig"));
    command
        .args(["worker", "open", name])
        .envs(stand_in.environment())
        .env("BRIG_HOME", home.path())
        .env("HOME", home.path())
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_ALLOW_PROTOCOL", "file");
    command
}

pub struct Open {
    child: Option<Child>,
    stdout: NamedTempFile,
}

impl Open {
    pub fn start(home: &BrigHome, stand_in: &SbxStandIn, more: &[&str]) -> Result<Self> {
        Self::spawn(open_ada(home, stand_in).args(more))
    }

    pub fn spawn(command: &mut Command) -> Result<Self> {
        let stdout = NamedTempFile::new()?;
        let child = command
            .process_group(0)
            .env("SSH_AUTH_SOCK", "/agent")
            .stdin(Stdio::null())
            .stdout(stdout.reopen()?)
            .stderr(Stdio::piped())
            .spawn()?;
        Ok(Self {
            child: Some(child),
            stdout,
        })
    }

    fn with_a_session(home: &BrigHome, stand_in: &SbxStandIn) -> Result<Self> {
        let runs = || {
            let calls = stand_in.calls()?;
            Ok::<_, anyhow::Error>(calls.iter().filter(|call| words(call) == RUN).count())
        };
        let before = runs()?;
        let open = Self::start(home, stand_in, &[])?;
        wait_until("a Session runs", || Ok(runs()? > before))?;
        Ok(open)
    }

    pub fn signal(&self, signal: Signal) -> Result<()> {
        let child = self.child.as_ref().context("it has ended")?;
        Ok(kill_process(Pid::from_child(child), signal)?)
    }

    pub fn signal_all(&self, signal: Signal) -> Result<()> {
        let child = self.child.as_ref().context("it has ended")?;
        Ok(kill_process_group(Pid::from_child(child), signal)?)
    }

    pub fn is_running(&mut self) -> Result<bool> {
        let child = self.child.as_mut().context("it has ended")?;
        Ok(child.try_wait()?.is_none())
    }

    pub fn ended(mut self) -> Result<Output> {
        wait_until("it ends", || Ok(!self.is_running()?))?;
        let child = self.child.take().context("it has ended")?;
        let mut output = child.wait_with_output()?;
        output.stdout = fs::read(&self.stdout)?;
        Ok(output)
    }

    pub fn wait_until_it_said(&self, stdout: &str) -> Result<()> {
        wait_until(stdout, || Ok(fs::read(&self.stdout)? == stdout.as_bytes()))
    }

    pub fn assert_ends(self, code: i32, stdout: &str, stderr: &str) -> Result<()> {
        let output = self.ended()?;
        let said = |bytes: &[u8]| String::from_utf8_lossy(bytes).into_owned();
        assert_eq!(said(&output.stderr), stderr);
        assert_eq!(said(&output.stdout), stdout);
        assert_eq!(output.status.code(), Some(code));
        Ok(())
    }
}

impl Drop for Open {
    fn drop(&mut self) {
        if let Some(child) = &mut self.child {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

pub fn expect_sandbox(stand_in: &SbxStandIn, state: &str) -> Result<()> {
    let listing = format!(r#"[{{ "name": "brig-ada", "status": "{state}" }}]"#);
    stand_in.expect(LS, &saying(&listing))
}

fn expect_a_stop_that_lasts(stand_in: &SbxStandIn) -> Result<()> {
    expect_sandbox(stand_in, "running")?;
    stand_in.expect(PKILL, &failing(""))?;
    let stop = Answer {
        lasts_until_let_go: true,
        ..Answer::default()
    };
    stand_in.expect(STOP, &stop)
}

pub fn wait_for_the_stop(stand_in: &SbxStandIn) -> Result<()> {
    wait_until("the Sandbox is stopped", || {
        Ok(made(stand_in)?.iter().any(|call| call == STOP))
    })
}

fn expect_session(stand_in: &SbxStandIn) -> Result<()> {
    let session = Answer {
        status: 1,
        lasts_until_let_go: true,
        ..Answer::default()
    };
    stand_in.expect(["run"], &session)
}

pub fn pane_of_ada(home: &BrigHome) -> Result<String> {
    let stand_in = SbxStandIn::new()?;
    stand_in.expect(LS, &saying("[]"))?;
    let listed = worker(home, &stand_in, &["list"]).code(0);
    let listed = String::from_utf8_lossy(&listed.get_output().stdout).into_owned();
    let pane = listed
        .lines()
        .find_map(|line| line.strip_prefix("  Pane: "));
    Ok(pane.context("no pane is listed")?.to_owned())
}

pub fn wait_for_pane(home: &BrigHome, standing: &str) -> Result<()> {
    wait_until(standing, || Ok(pane_of_ada(home)? == standing))
}

pub fn made(stand_in: &SbxStandIn) -> Result<Vec<Vec<String>>> {
    Ok(stand_in.calls()?.iter().map(words).collect())
}

#[test]
fn it_needs_a_running_coordinator() {
    let home = new_home().unwrap();
    let stand_in = SbxStandIn::new().unwrap();
    worker(&home, &stand_in, &["open", "ada"])
        .code(3)
        .stdout_eq("")
        .stderr_eq("error: the Coordinator is not running: start it with `brig coordinator run`\n");
    assert!(stand_in.calls().unwrap().is_empty());
}

#[test]
fn a_worker_with_nothing_to_do_gets_no_session() {
    let home = new_home().unwrap();
    live_workers_with_no_repository(home.paths(), &["ada"]).unwrap();
    let _coordinator = home.start_coordinator().unwrap();
    let stand_in = SbxStandIn::new().unwrap();
    for _ in 0..2 {
        worker(&home, &stand_in, &["open", "ada"])
            .code(0)
            .stdout_eq("nothing to do for `ada`\n")
            .stderr_eq("");
    }
    assert!(stand_in.calls().unwrap().is_empty());
    wait_for_pane(&home, "no pane").unwrap();
}

#[test]
fn a_claimable_task_gets_one_session_that_holds_the_pane() {
    let home = new_home().unwrap();
    live_workers_with_no_repository(home.paths(), &["ada"]).unwrap();
    let _coordinator = home.start_coordinator().unwrap();
    home.brig(["project", "add", "web"]).assert().code(0);
    let task = ["--project", "web", "--kind", "report", "--title", "Look"];
    home.brig(["task", "add", "--description", "Why?"])
        .args(task)
        .assert()
        .code(0);
    let stand_in = SbxStandIn::new().unwrap();
    expect_sandbox(&stand_in, "stopped").unwrap();
    expect_session(&stand_in).unwrap();
    let open = Open::with_a_session(&home, &stand_in).unwrap();
    assert_eq!(pane_of_ada(&home).unwrap(), "pane open");

    let another = SbxStandIn::new().unwrap();
    worker(&home, &another, &["open", "ada"])
        .code(1)
        .stdout_eq("")
        .stderr_eq(
            "error: the Coordinator refused: the Worker `ada` is already open in another pane\n",
        );
    assert!(another.calls().unwrap().is_empty());

    home.brig(["task", "cancel", "1"]).assert().code(0);
    stand_in.let_go().unwrap();
    open.assert_ends(0, "", "").unwrap();
    assert_eq!(made(&stand_in).unwrap(), [LS, RUN]);
    for call in stand_in.calls().unwrap() {
        let name = OsStr::new("SSH_AUTH_SOCK");
        assert!(!call.environment.contains_key(name));
    }
    wait_for_pane(&home, "no pane").unwrap();
}

#[test]
fn what_an_earlier_session_left_running_is_ended_first() {
    let (home, _) = home_with_a_held_task().unwrap();
    let _coordinator = home.start_coordinator().unwrap();
    for (state, pkill) in [
        ("running", Answer::default()),
        ("running", failing("")),
        ("unheard-of", failing("")),
    ] {
        let stand_in = SbxStandIn::new().unwrap();
        expect_sandbox(&stand_in, state).unwrap();
        stand_in.expect(PKILL, &pkill).unwrap();
        stand_in.expect(STOP, &Answer::default()).unwrap();
        stand_in.expect(RUN, &failing("")).unwrap();
        worker(&home, &stand_in, &["open", "ada"])
            .code(0)
            .stdout_eq("")
            .stderr_eq("");
        assert_eq!(made(&stand_in).unwrap(), [LS, PKILL, STOP, RUN]);
    }
}

#[test]
fn a_sandbox_that_cannot_be_stopped_or_is_gone_gets_no_session() {
    let (home, _) = home_with_a_held_task().unwrap();
    let _coordinator = home.start_coordinator().unwrap();
    let stand_in = SbxStandIn::new().unwrap();
    expect_sandbox(&stand_in, "running").unwrap();
    stand_in.expect(PKILL, &Answer::default()).unwrap();
    stand_in.expect(STOP, &failing("no daemon")).unwrap();
    worker(&home, &stand_in, &["open", "ada"])
        .code(1)
        .stdout_eq("")
        .stderr_eq(
            "error: no Session is started, because the Sandbox brig-ada could not be stopped: \
             `sbx stop` ended with [..]: no daemon\n",
        );
    assert_eq!(made(&stand_in).unwrap(), [LS, PKILL, STOP]);

    let stand_in = SbxStandIn::new().unwrap();
    stand_in.expect(LS, &saying("[]")).unwrap();
    worker(&home, &stand_in, &["open", "ada"])
        .code(1)
        .stdout_eq("")
        .stderr_eq(
            "error: the Worker ada has no Sandbox any more: `brig worker recreate ada` makes a \
             new one\n",
        );
    assert_eq!(made(&stand_in).unwrap(), [LS]);
}

#[test]
fn a_worker_that_is_removed_unfinished_or_unknown_is_not_opened() {
    let (home, _) = home_with_a_held_task().unwrap();
    one_pending_worker(home.paths(), "grace").unwrap();
    let _coordinator = home.start_coordinator().unwrap();
    let stand_in = SbxStandIn::new().unwrap();
    stand_in.expect(["ls"], &saying("brig-ada\n")).unwrap();
    stand_in.expect(["rm"], &failing("no daemon")).unwrap();
    worker(&home, &stand_in, &["remove", "ada", "--force"]).code(1);
    for (name, stderr) in [
        ("ada", "error: the Worker ada is removed\n"),
        (
            "grace",
            "error: the Coordinator refused: the Worker `grace` is unfinished: [..]\n",
        ),
        (
            "mary",
            "error: the Coordinator refused: there is no Worker named `mary`\n",
        ),
    ] {
        worker(&home, &stand_in, &["open", name])
            .code(1)
            .stdout_eq("")
            .stderr_eq(stderr);
    }
    assert_eq!(stand_in.calls().unwrap().len(), 2);
}

#[test]
fn a_worker_removed_while_it_is_open_ends_the_command() {
    let (home, _) = home_with_a_held_task().unwrap();
    let _coordinator = home.start_coordinator().unwrap();
    let stand_in = SbxStandIn::new().unwrap();
    expect_sandbox(&stand_in, "stopped").unwrap();
    expect_session(&stand_in).unwrap();
    let open = Open::with_a_session(&home, &stand_in).unwrap();
    let removing = SbxStandIn::new().unwrap();
    removing.expect(["ls"], &Answer::default()).unwrap();
    worker(&home, &removing, &["remove", "ada", "--force"]).code(0);
    open.assert_ends(1, "", "error: the Worker ada is removed\n")
        .unwrap();
}

#[test]
fn a_pane_whose_holder_was_killed_is_no_pane_at_once() {
    let (home, _) = home_with_a_held_task().unwrap();
    let _coordinator = home.start_coordinator().unwrap();
    let stand_in = SbxStandIn::new().unwrap();
    for _ in 0..2 {
        expect_sandbox(&stand_in, "stopped").unwrap();
        expect_session(&stand_in).unwrap();
    }
    let killed = Open::with_a_session(&home, &stand_in).unwrap();
    assert_eq!(pane_of_ada(&home).unwrap(), "pane open");
    killed.signal(Signal::KILL).unwrap();
    wait_for_pane(&home, "no pane").unwrap();
    let next = Open::with_a_session(&home, &stand_in).unwrap();
    stand_in.let_go().unwrap();
    next.assert_ends(0, "", "").unwrap();
}

#[test]
fn a_session_outlives_a_restart_of_the_coordinator_and_gets_its_pane_back() {
    let (home, _) = home_with_a_held_task().unwrap();
    let coordinator = home.start_coordinator().unwrap();
    let stand_in = SbxStandIn::new().unwrap();
    expect_sandbox(&stand_in, "stopped").unwrap();
    expect_session(&stand_in).unwrap();
    let mut open = Open::with_a_session(&home, &stand_in).unwrap();
    let asked = Instant::now();
    coordinator.stop(Signal::TERM).unwrap();
    assert!(asked.elapsed() < Duration::from_secs(4));
    sleep(Duration::from_millis(1_500));
    assert!(open.is_running().unwrap());

    let _coordinator = home.start_coordinator().unwrap();
    wait_for_pane(&home, "pane open").unwrap();
    stand_in.let_go().unwrap();
    open.assert_ends(0, "", "").unwrap();
    assert_eq!(made(&stand_in).unwrap(), [LS, RUN]);
}

#[test]
fn a_session_can_be_left_while_the_coordinator_is_away() {
    let (home, _) = home_with_a_held_task().unwrap();
    let coordinator = home.start_coordinator().unwrap();
    let stand_in = SbxStandIn::new().unwrap();
    expect_sandbox(&stand_in, "stopped").unwrap();
    expect_session(&stand_in).unwrap();
    let open = Open::with_a_session(&home, &stand_in).unwrap();
    coordinator.stop(Signal::TERM).unwrap();
    stand_in.let_go().unwrap();
    open.assert_ends(0, "", "").unwrap();
}

#[test]
fn a_pane_that_another_took_while_the_coordinator_was_away_is_given_up() {
    let (home, _) = home_with_a_held_task().unwrap();
    let coordinator = home.start_coordinator().unwrap();
    let first = SbxStandIn::new().unwrap();
    let second = SbxStandIn::new().unwrap();
    for stand_in in [&first, &second] {
        expect_sandbox(stand_in, "stopped").unwrap();
        expect_session(stand_in).unwrap();
    }
    let late = Open::with_a_session(&home, &first).unwrap();
    late.signal(Signal::STOP).unwrap();
    coordinator.stop(Signal::KILL).unwrap();
    let _coordinator = home.start_coordinator().unwrap();
    let mut early = Open::with_a_session(&home, &second).unwrap();
    late.signal(Signal::CONT).unwrap();
    late.assert_ends(
        1,
        "",
        "error: this pane lost the Worker ada while the Coordinator was away: the Coordinator \
         refused: the Worker `ada` is already open in another pane\n",
    )
    .unwrap();
    assert!(early.is_running().unwrap());
    assert_eq!(pane_of_ada(&home).unwrap(), "pane open");
    assert_eq!(made(&first).unwrap(), [LS, RUN]);
    second.let_go().unwrap();
    early.assert_ends(0, "", "").unwrap();
}

#[test]
fn a_pane_lost_before_the_session_gets_none() {
    let (home, _) = home_with_a_held_task().unwrap();
    let coordinator = home.start_coordinator().unwrap();
    let first = SbxStandIn::new().unwrap();
    let second = SbxStandIn::new().unwrap();
    expect_a_stop_that_lasts(&first).unwrap();
    expect_sandbox(&second, "stopped").unwrap();
    expect_session(&second).unwrap();
    let late = Open::start(&home, &first, &[]).unwrap();
    wait_for_the_stop(&first).unwrap();
    coordinator.stop(Signal::TERM).unwrap();
    let _coordinator = home.start_coordinator().unwrap();
    let early = Open::with_a_session(&home, &second).unwrap();
    first.let_go().unwrap();
    late.assert_ends(
        1,
        "",
        "error: this pane lost the Worker ada while the Coordinator was away: the Coordinator \
         refused: the Worker `ada` is already open in another pane\n",
    )
    .unwrap();
    assert_eq!(made(&first).unwrap(), [LS, PKILL, STOP]);
    second.let_go().unwrap();
    early.assert_ends(0, "", "").unwrap();
}

#[test]
fn a_session_waits_for_a_coordinator_that_went_away_before_it() {
    let (home, _) = home_with_a_held_task().unwrap();
    let coordinator = home.start_coordinator().unwrap();
    let stand_in = SbxStandIn::new().unwrap();
    expect_a_stop_that_lasts(&stand_in).unwrap();
    stand_in.expect(RUN, &failing("")).unwrap();
    let open = Open::start(&home, &stand_in, &[]).unwrap();
    wait_for_the_stop(&stand_in).unwrap();
    coordinator.stop(Signal::TERM).unwrap();
    stand_in.let_go().unwrap();
    sleep(Duration::from_millis(1_500));
    assert_eq!(made(&stand_in).unwrap(), [LS, PKILL, STOP]);
    let _coordinator = home.start_coordinator().unwrap();
    let waited = "warning: no Session is started before the Coordinator is back\n";
    open.assert_ends(0, "", waited).unwrap();
    assert_eq!(made(&stand_in).unwrap(), [LS, PKILL, STOP, RUN]);
}

#[test]
fn a_task_that_is_gone_before_the_session_gets_none() {
    let (home, _) = home_with_a_held_task().unwrap();
    let _coordinator = home.start_coordinator().unwrap();
    let stand_in = SbxStandIn::new().unwrap();
    expect_a_stop_that_lasts(&stand_in).unwrap();
    let open = Open::start(&home, &stand_in, &[]).unwrap();
    wait_for_the_stop(&stand_in).unwrap();
    home.brig(["task", "cancel", "1"]).assert().code(0);
    stand_in.let_go().unwrap();
    open.assert_ends(0, "nothing to do for `ada`\n", "")
        .unwrap();
    assert_eq!(made(&stand_in).unwrap(), [LS, PKILL, STOP]);
}

fn screen_and_terminal() -> Result<(File, File)> {
    let screen = File::from(openpt(OpenptFlags::RDWR | OpenptFlags::NOCTTY)?);
    grantpt(&screen)?;
    unlockpt(&screen)?;
    fcntl_setfd(&screen, FdFlags::CLOEXEC)?;
    let name = ptsname(&screen, Vec::new())?;
    let flags = OFlags::RDWR | OFlags::NOCTTY | OFlags::CLOEXEC;
    Ok((screen, File::from(open(name, flags, Mode::empty())?)))
}

#[test]
fn the_terminal_is_put_back_after_a_session_that_kept_its_pane() {
    let (mut screen, terminal) = screen_and_terminal().unwrap();
    let (home, _) = home_with_a_held_task().unwrap();
    let _coordinator = home.start_coordinator().unwrap();
    let stand_in = SbxStandIn::new().unwrap();
    expect_sandbox(&stand_in, "stopped").unwrap();
    let stopped_from_outside = Answer {
        status: 1,
        ..saying("\x1b[?1049h\x1b[?25l")
    };
    stand_in.expect(RUN, &stopped_from_outside).unwrap();
    let ended = open_ada(&home, &stand_in)
        .stdin(terminal.try_clone().unwrap())
        .stdout(terminal.try_clone().unwrap())
        .status()
        .unwrap();
    assert_eq!(ended.code(), Some(0));
    drop(terminal);
    let mut shown = Vec::new();
    let _ = screen.read_to_end(&mut shown);
    let shown = String::from_utf8_lossy(&shown).into_owned();
    let (_, after) = shown.split_once("\x1b[?25l").unwrap();
    assert!(after.contains("\x1b[?1049l"), "{shown:?}");
    assert!(after.contains("\x1b[?25h"), "{shown:?}");
}

#[test]
fn a_signal_ends_the_session_also_when_it_comes_again() {
    let (home, _) = home_with_a_held_task().unwrap();
    let _coordinator = home.start_coordinator().unwrap();
    for (signal, code) in [(Signal::HUP, 129), (Signal::INT, 130), (Signal::TERM, 143)] {
        let stand_in = SbxStandIn::new().unwrap();
        expect_sandbox(&stand_in, "stopped").unwrap();
        expect_session(&stand_in).unwrap();
        let open = Open::with_a_session(&home, &stand_in).unwrap();
        stand_in.expect(PKILL, &failing("")).unwrap();
        let stop = Answer {
            lasts_until_let_go: true,
            ..Answer::default()
        };
        stand_in.expect(STOP, &stop).unwrap();
        open.signal_all(signal).unwrap();
        wait_for_the_stop(&stand_in).unwrap();
        open.signal_all(signal).unwrap();
        assert_eq!(pane_of_ada(&home).unwrap(), "pane open");
        stand_in.let_go().unwrap();
        open.assert_ends(code, "", "").unwrap();
        assert_eq!(made(&stand_in).unwrap(), [LS, RUN, PKILL, STOP]);
    }
}

#[test]
fn a_signal_leaves_the_session_of_a_pane_that_took_the_worker_alone() {
    let (home, _) = home_with_a_held_task().unwrap();
    let coordinator = home.start_coordinator().unwrap();
    let first = SbxStandIn::new().unwrap();
    let second = SbxStandIn::new().unwrap();
    for stand_in in [&first, &second] {
        expect_sandbox(stand_in, "stopped").unwrap();
        expect_session(stand_in).unwrap();
    }
    let late = Open::with_a_session(&home, &first).unwrap();
    late.signal(Signal::STOP).unwrap();
    coordinator.stop(Signal::KILL).unwrap();
    let _coordinator = home.start_coordinator().unwrap();
    let early = Open::with_a_session(&home, &second).unwrap();
    late.signal(Signal::TERM).unwrap();
    late.signal(Signal::CONT).unwrap();
    late.ended().unwrap();
    assert_eq!(made(&first).unwrap(), [LS, RUN]);
    second.let_go().unwrap();
    early.assert_ends(0, "", "").unwrap();
}

#[test]
fn a_terminal_that_is_gone_ends_the_session() {
    let (screen, terminal) = screen_and_terminal().unwrap();
    let (home, _) = home_with_a_held_task().unwrap();
    let _coordinator = home.start_coordinator().unwrap();
    let stand_in = SbxStandIn::new().unwrap();
    expect_sandbox(&stand_in, "stopped").unwrap();
    expect_session(&stand_in).unwrap();
    let mut open = open_ada(&home, &stand_in)
        .stdin(terminal)
        .stdout(Stdio::null())
        .spawn()
        .unwrap();
    wait_until("a Session runs", || Ok(made(&stand_in)?.len() == 2)).unwrap();
    stand_in.expect(PKILL, &failing("")).unwrap();
    stand_in.expect(STOP, &Answer::default()).unwrap();
    drop(screen);
    stand_in.let_go().unwrap();
    assert_eq!(open.wait().unwrap().code(), Some(129));
    assert_eq!(made(&stand_in).unwrap(), [LS, RUN, PKILL, STOP]);
}
