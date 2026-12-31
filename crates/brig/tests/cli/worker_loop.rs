use std::fs;
use std::thread::sleep;
use std::time::{Duration, Instant};

use anyhow::Result;
use brig_testkit::{
    Answer, BrigHome, LiveWorker, RunningCoordinator, SbxStandIn, Signal, built_program,
    live_workers_with_no_repository,
};
use rustix::process::{Pid, kill_process, test_kill_process};

use crate::new_home;
use crate::worker::{failing, home_with_a_held_task, saying, worker};
use crate::worker_open::{
    LS, Open, PKILL, STOP, expect_sandbox, made, pane_of_ada, wait_for_pane, wait_until,
};

const RUN: &[&str] = &["run", "--name", "brig-ada", "--", "/brig-work"];
const WAITING: &str = "waiting for a Task for `ada`\n";

pub fn expect_session_until(stand_in: &SbxStandIn, call: &[&str]) -> Result<()> {
    let session = Answer {
        status: 1,
        lasts_until_call: call.iter().map(Into::into).collect(),
        ..Answer::default()
    };
    stand_in.expect(RUN, &session)
}

pub fn expect_the_end(stand_in: &SbxStandIn) -> Result<()> {
    stand_in.expect(PKILL, &Answer::default())?;
    stand_in.expect(STOP, &Answer::default())
}

pub fn wait_for_calls(stand_in: &SbxStandIn, calls: &[&[&str]]) {
    let mut last = Vec::new();
    let waited = wait_until("the calls are made", || {
        last = made(stand_in)?;
        Ok(last.len() >= calls.len())
    });
    assert_eq!(last, calls, "{waited:?}");
}

pub fn home_with_workers(
    names: &[&str],
) -> Result<(BrigHome, Vec<LiveWorker>, RunningCoordinator)> {
    let home = new_home()?;
    let workers = live_workers_with_no_repository(home.paths(), names)?;
    let coordinator = home.start_coordinator()?;
    home.brig(["project", "add", "web"]).assert().code(0);
    Ok((home, workers, coordinator))
}

pub fn add_task(home: &BrigHome) {
    home.brig(["task", "add", "--project", "web", "--kind", "report"])
        .args(["--title", "Look", "--description", "Why?"])
        .assert()
        .code(0);
}

fn ask_for_a_task(home: &BrigHome, worker: &LiveWorker) -> Result<()> {
    let program = built_program("brig-worker", "brig-worker")?;
    let url = format!("http://127.0.0.1:{}", worker.port);
    let agent = home.path().join(&worker.name);
    fs::create_dir_all(&agent)?;
    home.command(program)
        .arg("next")
        .env("BRIG_COORDINATOR_URL", url)
        .env("BRIG_WORKER_TOKEN", &worker.token)
        .env("SANDBOX_NAME", "test")
        .env("HOME", agent)
        .assert()
        .code(0);
    Ok(())
}

fn holder_of_the_task(home: &BrigHome) -> String {
    let shown = home.brig(["task", "show", "1", "--json"]).assert().code(0);
    String::from_utf8_lossy(&shown.get_output().stdout).into_owned()
}

#[test]
fn each_task_gets_a_session_of_its_own_and_none_runs_between_them() {
    let (home, workers, _coordinator) = home_with_workers(&["ada"]).unwrap();
    let stand_in = SbxStandIn::new().unwrap();
    let mut open = Open::start(&home, &stand_in, &["--loop"]).unwrap();
    wait_for_pane(&home, "looping").unwrap();
    wait_for_calls(&stand_in, &[]);

    let mut calls: Vec<&[&str]> = Vec::new();
    for (task, outlives_pkill) in [("1", false), ("2", true)] {
        expect_sandbox(&stand_in, "stopped").unwrap();
        expect_session_until(&stand_in, if outlives_pkill { STOP } else { PKILL }).unwrap();
        add_task(&home);
        calls.extend([LS, RUN]);
        wait_for_calls(&stand_in, &calls);
        ask_for_a_task(&home, &workers[0]).unwrap();
        assert!(open.is_running().unwrap());
        assert_eq!(made(&stand_in).unwrap(), calls);
        assert_eq!(pane_of_ada(&home).unwrap(), "looping");

        expect_the_end(&stand_in).unwrap();
        home.brig(["task", "cancel", task]).assert().code(0);
        calls.extend([PKILL, STOP]);
        wait_for_calls(&stand_in, &calls);
    }
    open.wait_until_it_said(&WAITING.repeat(3)).unwrap();
    open.signal(Signal::INT).unwrap();
    open.assert_ends(130, &WAITING.repeat(3), "").unwrap();
    assert_eq!(made(&stand_in).unwrap(), calls);
    assert_eq!(pane_of_ada(&home).unwrap(), "no pane");
}

#[test]
fn a_session_that_dies_is_started_again_with_no_stop() {
    let (home, _) = home_with_a_held_task().unwrap();
    let _coordinator = home.start_coordinator().unwrap();
    let stand_in = SbxStandIn::new().unwrap();
    expect_sandbox(&stand_in, "stopped").unwrap();
    for _ in 0..2 {
        stand_in.expect(RUN, &failing("")).unwrap();
    }
    expect_session_until(&stand_in, PKILL).unwrap();
    let open = Open::start(&home, &stand_in, &["--loop"]).unwrap();
    wait_for_calls(&stand_in, &[LS, RUN, RUN, RUN]);
    expect_the_end(&stand_in).unwrap();
    open.signal(Signal::HUP).unwrap();
    open.assert_ends(129, "", "").unwrap();
    assert_eq!(made(&stand_in).unwrap(), [LS, RUN, RUN, RUN, PKILL, STOP]);
    assert!(holder_of_the_task(&home).contains("\"ada\""));
}

#[test]
fn it_gives_up_after_three_short_sessions_and_the_task_stays_held() {
    let (home, _) = home_with_a_held_task().unwrap();
    let _coordinator = home.start_coordinator().unwrap();
    let stand_in = SbxStandIn::new().unwrap();
    expect_sandbox(&stand_in, "stopped").unwrap();
    for _ in 0..3 {
        stand_in.expect(RUN, &failing("")).unwrap();
    }
    worker(&home, &stand_in, &["open", "ada", "--loop"])
        .code(1)
        .stdout_eq("")
        .stderr_eq(
            "error: gave up on the Worker ada: 3 Sessions in a row each ended within 60 seconds, \
             and it still holds Task 1\n",
        );
    assert_eq!(made(&stand_in).unwrap(), [LS, RUN, RUN, RUN]);
    assert!(holder_of_the_task(&home).contains("\"ada\""));
}

#[test]
fn it_gives_up_on_sessions_that_never_get_to_claim_a_task() {
    let (home, _, _coordinator) = home_with_workers(&["ada"]).unwrap();
    add_task(&home);
    let stand_in = SbxStandIn::new().unwrap();
    for _ in 0..3 {
        expect_sandbox(&stand_in, "stopped").unwrap();
        stand_in.expect(RUN, &failing("")).unwrap();
    }
    worker(&home, &stand_in, &["open", "ada", "--loop"])
        .code(1)
        .stdout_eq("")
        .stderr_eq(
            "error: gave up on the Worker ada: 3 Sessions in a row each ended within 60 seconds, \
             and none of them claimed a Task\n",
        );
    assert_eq!(made(&stand_in).unwrap(), [LS, RUN, LS, RUN, LS, RUN]);
}

#[test]
fn a_session_that_gets_no_task_is_ended_like_any_other() {
    let (home, workers, _coordinator) = home_with_workers(&["ada", "grace"]).unwrap();
    let stand_in = SbxStandIn::new().unwrap();
    expect_sandbox(&stand_in, "stopped").unwrap();
    expect_session_until(&stand_in, PKILL).unwrap();
    add_task(&home);
    let open = Open::start(&home, &stand_in, &["--loop"]).unwrap();
    wait_for_calls(&stand_in, &[LS, RUN]);
    expect_the_end(&stand_in).unwrap();
    ask_for_a_task(&home, &workers[1]).unwrap();
    wait_for_calls(&stand_in, &[LS, RUN, PKILL, STOP]);
    open.wait_until_it_said(WAITING).unwrap();
    open.signal(Signal::TERM).unwrap();
    open.assert_ends(143, WAITING, "").unwrap();
}

#[test]
fn a_session_whose_task_became_another_unseen_is_ended() {
    let (home, ada) = home_with_a_held_task().unwrap();
    let coordinator = home.start_coordinator().unwrap();
    let stand_in = SbxStandIn::new().unwrap();
    expect_sandbox(&stand_in, "stopped").unwrap();
    expect_session_until(&stand_in, PKILL).unwrap();
    let open = Open::start(&home, &stand_in, &["--loop"]).unwrap();
    wait_for_calls(&stand_in, &[LS, RUN]);
    open.signal(Signal::STOP).unwrap();
    coordinator.stop(Signal::KILL).unwrap();
    let _coordinator = home.start_coordinator().unwrap();
    add_task(&home);
    home.brig(["task", "cancel", "1"]).assert().code(0);
    ask_for_a_task(&home, &ada).unwrap();

    expect_the_end(&stand_in).unwrap();
    expect_session_until(&stand_in, PKILL).unwrap();
    open.signal(Signal::CONT).unwrap();
    wait_for_calls(&stand_in, &[LS, RUN, PKILL, STOP, RUN]);
    expect_the_end(&stand_in).unwrap();
    open.signal(Signal::TERM).unwrap();
    open.assert_ends(143, "", "").unwrap();
}

#[test]
fn a_sandbox_that_cannot_be_stopped_after_a_task_gets_no_other_session() {
    let (home, _) = home_with_a_held_task().unwrap();
    let _coordinator = home.start_coordinator().unwrap();
    add_task(&home);
    let stand_in = SbxStandIn::new().unwrap();
    expect_sandbox(&stand_in, "stopped").unwrap();
    expect_session_until(&stand_in, PKILL).unwrap();
    let open = Open::start(&home, &stand_in, &["--loop"]).unwrap();
    wait_for_calls(&stand_in, &[LS, RUN]);
    stand_in.expect(PKILL, &Answer::default()).unwrap();
    stand_in.expect(STOP, &failing("no daemon")).unwrap();
    home.brig(["task", "cancel", "1"]).assert().code(0);
    open.assert_ends(
        1,
        "",
        "error: no Session is started, because the Sandbox brig-ada could not be stopped: \
         `sbx stop` ended with exit status: 1: no daemon\n",
    )
    .unwrap();
    assert_eq!(made(&stand_in).unwrap(), [LS, RUN, PKILL, STOP]);
}

#[test]
fn a_waiting_loop_outlives_a_restart_of_the_coordinator_and_ends_with_its_worker() {
    let (home, _, coordinator) = home_with_workers(&["ada"]).unwrap();
    let stand_in = SbxStandIn::new().unwrap();
    let open = Open::start(&home, &stand_in, &["--loop"]).unwrap();
    wait_for_pane(&home, "looping").unwrap();
    coordinator.stop(Signal::TERM).unwrap();
    let _coordinator = home.start_coordinator().unwrap();
    wait_for_pane(&home, "looping").unwrap();
    let removing = SbxStandIn::new().unwrap();
    removing.expect(["ls"], &Answer::default()).unwrap();
    worker(&home, &removing, &["remove", "ada"]).code(0);
    let away = "warning: no Session is started before the Coordinator is back\n";
    let removed = format!("{away}error: the Worker ada is removed\n");
    open.assert_ends(1, WAITING, &removed).unwrap();
}

#[test]
fn a_loop_whose_worker_another_pane_took_leaves_that_ones_session_alone() {
    let (home, _) = home_with_a_held_task().unwrap();
    let coordinator = home.start_coordinator().unwrap();
    let first = SbxStandIn::new().unwrap();
    let second = SbxStandIn::new().unwrap();
    for stand_in in [&first, &second] {
        expect_sandbox(stand_in, "stopped").unwrap();
        expect_session_until(stand_in, PKILL).unwrap();
    }
    let late = Open::start(&home, &first, &["--loop"]).unwrap();
    wait_for_calls(&first, &[LS, RUN]);
    late.signal(Signal::STOP).unwrap();
    coordinator.stop(Signal::KILL).unwrap();
    let _coordinator = home.start_coordinator().unwrap();
    let _early = Open::start(&home, &second, &["--loop"]).unwrap();
    wait_for_calls(&second, &[LS, RUN]);
    late.signal(Signal::CONT).unwrap();
    late.assert_ends(
        1,
        "",
        "error: this pane lost the Worker ada while the Coordinator was away: the Coordinator \
         refused: the Worker `ada` is already open in another pane\n",
    )
    .unwrap();
    assert_eq!(made(&first).unwrap(), [LS, RUN]);
}

#[test]
fn a_sandbox_that_does_not_answer_is_stopped_all_the_same() {
    let (home, _) = home_with_a_held_task().unwrap();
    let _coordinator = home.start_coordinator().unwrap();
    let stand_in = SbxStandIn::new().unwrap();
    expect_sandbox(&stand_in, "stopped").unwrap();
    expect_session_until(&stand_in, STOP).unwrap();
    let open = Open::start(&home, &stand_in, &["--loop"]).unwrap();
    wait_for_calls(&stand_in, &[LS, RUN]);
    let hangs = Answer {
        lasts_until_let_go: true,
        ..Answer::default()
    };
    stand_in.expect(PKILL, &hangs).unwrap();
    stand_in.expect(STOP, &Answer::default()).unwrap();
    home.brig(["task", "cancel", "1"]).assert().code(0);
    open.wait_until_it_said(WAITING).unwrap();
    open.signal(Signal::TERM).unwrap();
    open.assert_ends(143, WAITING, "").unwrap();
    assert_eq!(made(&stand_in).unwrap(), [LS, RUN, PKILL, STOP]);
}

#[test]
fn a_signal_leaves_no_sbx_run_behind_that_ignores_being_ended() {
    let (home, _) = home_with_a_held_task().unwrap();
    let _coordinator = home.start_coordinator().unwrap();
    let stand_in = SbxStandIn::new().unwrap();
    expect_sandbox(&stand_in, "stopped").unwrap();
    let session = Answer {
        lasts_until_let_go: true,
        ..Answer::default()
    };
    stand_in.expect(RUN, &session).unwrap();
    let open = Open::start(&home, &stand_in, &["--loop"]).unwrap();
    wait_for_calls(&stand_in, &[LS, RUN]);
    let session = stand_in.calls().unwrap()[1].process;
    let session = Pid::from_raw(session.try_into().unwrap()).unwrap();
    kill_process(session, Signal::STOP).unwrap();
    for _ in 0..2 {
        stand_in.expect(PKILL, &failing("")).unwrap();
        stand_in.expect(STOP, &Answer::default()).unwrap();
    }
    home.brig(["task", "cancel", "1"]).assert().code(0);
    wait_for_calls(&stand_in, &[LS, RUN, PKILL, STOP]);
    sleep(Duration::from_millis(500));
    open.signal(Signal::TERM).unwrap();
    open.assert_ends(143, "", "").unwrap();
    assert!(test_kill_process(session).is_err());
    assert_eq!(
        made(&stand_in).unwrap(),
        [LS, RUN, PKILL, STOP, PKILL, STOP]
    );
}

#[test]
fn claude_gets_time_to_send_its_usage_when_sbx_run_is_gone_before_it() {
    let (home, _) = home_with_a_held_task().unwrap();
    let _coordinator = home.start_coordinator().unwrap();
    let stand_in = SbxStandIn::new().unwrap();
    expect_sandbox(&stand_in, "stopped").unwrap();
    expect_session_until(&stand_in, STOP).unwrap();
    let open = Open::start(&home, &stand_in, &["--loop"]).unwrap();
    wait_for_calls(&stand_in, &[LS, RUN]);
    expect_the_end(&stand_in).unwrap();
    open.signal_all(Signal::HUP).unwrap();
    wait_for_calls(&stand_in, &[LS, RUN, PKILL]);
    let ended = Instant::now();
    wait_for_calls(&stand_in, &[LS, RUN, PKILL, STOP]);
    assert!(ended.elapsed() > Duration::from_millis(800));
    open.assert_ends(129, "", "").unwrap();
}

#[test]
fn short_sessions_are_not_counted_against_a_later_task() {
    let (home, _, _coordinator) = home_with_workers(&["ada"]).unwrap();
    add_task(&home);
    let stand_in = SbxStandIn::new().unwrap();
    for _ in 0..2 {
        expect_sandbox(&stand_in, "stopped").unwrap();
        stand_in.expect(RUN, &failing("")).unwrap();
    }
    let slow = Answer {
        lasts_until_let_go: true,
        ..saying(r#"[{ "name": "brig-ada", "status": "stopped" }]"#)
    };
    stand_in.expect(LS, &slow).unwrap();
    let open = Open::start(&home, &stand_in, &["--loop"]).unwrap();
    wait_for_calls(&stand_in, &[LS, RUN, LS, RUN, LS]);
    home.brig(["task", "cancel", "1"]).assert().code(0);
    stand_in.let_go().unwrap();
    open.wait_until_it_said(WAITING).unwrap();

    expect_sandbox(&stand_in, "stopped").unwrap();
    stand_in.expect(RUN, &failing("")).unwrap();
    expect_sandbox(&stand_in, "stopped").unwrap();
    expect_session_until(&stand_in, PKILL).unwrap();
    add_task(&home);
    wait_for_calls(&stand_in, &[LS, RUN, LS, RUN, LS, LS, RUN, LS, RUN]);
    expect_the_end(&stand_in).unwrap();
    open.signal(Signal::TERM).unwrap();
    open.assert_ends(143, WAITING, "").unwrap();
}
