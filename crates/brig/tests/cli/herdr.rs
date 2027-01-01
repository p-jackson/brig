use std::ffi::OsStr;
use std::process::Command;
use std::time::{Duration, Instant};

use anyhow::Result;
use brig_testkit::{Answer, BrigHome, SbxStandIn, Signal};

use crate::worker::{failing, home_with_a_held_task, words};
use crate::worker_loop::{
    add_task, expect_session_until, expect_the_end, home_with_workers, wait_for_calls,
};
use crate::worker_open::{LS, Open, PKILL, STOP, expect_sandbox, made, open_ada};

const RUN: &[&str] = &["run", "--name", "brig-ada"];
const RUN_LOOPING: &[&str] = &["run", "--name", "brig-ada", "--", "/brig-work"];
const NAME: &[&str] = &[
    "herdr",
    "pane",
    "report-metadata",
    "w4:p7",
    "--source",
    "brig",
    "--display-agent",
    "ada",
];
const CLEAR: &[&str] = &[
    "herdr",
    "pane",
    "report-metadata",
    "w4:p7",
    "--source",
    "brig",
    "--clear-display-agent",
];

fn open_in_herdr(home: &BrigHome, stand_in: &SbxStandIn) -> Command {
    let mut command = open_ada(home, stand_in);
    command
        .env("HERDR_PANE_ID", "w4:p7")
        .env("HERDR_SOCKET_PATH", home.path().join("herdr.sock"));
    command
}

fn assert_only_sessions_have_the_hint(stand_in: &SbxStandIn) -> Result<()> {
    for call in stand_in.calls()? {
        let hint = call.environment.get(OsStr::new("HERDR_AGENT"));
        let is_session = call.arguments.first().is_some_and(|word| word == "run");
        let expected = is_session.then_some(OsStr::new("claude"));
        assert_eq!(hint.map(AsRef::as_ref), expected, "{:?}", words(&call));
    }
    Ok(())
}

#[test]
fn a_session_is_shown_under_the_name_of_its_worker_until_it_is_left() {
    let (home, _) = home_with_a_held_task().unwrap();
    let _coordinator = home.start_coordinator().unwrap();
    let stand_in = SbxStandIn::new().unwrap();
    expect_sandbox(&stand_in, "running").unwrap();
    expect_the_end(&stand_in).unwrap();
    for (call, answer) in [
        (NAME, Answer::default()),
        (RUN, failing("")),
        (CLEAR, Answer::default()),
    ] {
        stand_in.expect(call, &answer).unwrap();
    }
    let open = Open::spawn(&mut open_in_herdr(&home, &stand_in)).unwrap();
    open.assert_ends(0, "", "").unwrap();
    assert_eq!(
        made(&stand_in).unwrap(),
        [LS, PKILL, STOP, NAME, RUN, CLEAR]
    );
    assert_only_sessions_have_the_hint(&stand_in).unwrap();
}

#[test]
fn a_loop_names_its_pane_once_and_clears_it_when_a_signal_ends_it() {
    let (home, _, _coordinator) = home_with_workers(&["ada"]).unwrap();
    let stand_in = SbxStandIn::new().unwrap();
    stand_in.expect(NAME, &Answer::default()).unwrap();
    add_task(&home);
    for _ in 0..2 {
        expect_sandbox(&stand_in, "stopped").unwrap();
    }
    stand_in.expect(RUN_LOOPING, &failing("")).unwrap();
    expect_session_until(&stand_in, PKILL).unwrap();
    let open = Open::spawn(open_in_herdr(&home, &stand_in).arg("--loop")).unwrap();
    let mut calls = vec![LS, NAME, RUN_LOOPING, LS, RUN_LOOPING];
    wait_for_calls(&stand_in, &calls);
    expect_the_end(&stand_in).unwrap();
    stand_in.expect(CLEAR, &Answer::default()).unwrap();
    open.signal_all(Signal::HUP).unwrap();
    open.assert_ends(129, "", "").unwrap();
    calls.extend([PKILL, STOP, CLEAR]);
    assert_eq!(made(&stand_in).unwrap(), calls);
    assert_only_sessions_have_the_hint(&stand_in).unwrap();
}

#[test]
fn a_loop_that_gives_up_clears_the_name() {
    let (home, _) = home_with_a_held_task().unwrap();
    let _coordinator = home.start_coordinator().unwrap();
    let stand_in = SbxStandIn::new().unwrap();
    expect_sandbox(&stand_in, "stopped").unwrap();
    for call in [NAME, CLEAR] {
        stand_in.expect(call, &Answer::default()).unwrap();
    }
    for _ in 0..3 {
        stand_in.expect(RUN_LOOPING, &failing("")).unwrap();
    }
    let open = Open::spawn(open_in_herdr(&home, &stand_in).arg("--loop")).unwrap();
    assert_eq!(open.ended().unwrap().status.code(), Some(1));
    assert_eq!(
        made(&stand_in).unwrap(),
        [LS, NAME, RUN_LOOPING, RUN_LOOPING, RUN_LOOPING, CLEAR]
    );
    assert_only_sessions_have_the_hint(&stand_in).unwrap();
}

#[test]
fn a_loop_names_its_pane_again_until_herdr_takes_the_name() {
    let (home, _) = home_with_a_held_task().unwrap();
    let _coordinator = home.start_coordinator().unwrap();
    let stand_in = SbxStandIn::new().unwrap();
    expect_sandbox(&stand_in, "stopped").unwrap();
    stand_in.expect(NAME, &failing("busy")).unwrap();
    for call in [NAME, CLEAR] {
        stand_in.expect(call, &Answer::default()).unwrap();
    }
    for _ in 0..3 {
        stand_in.expect(RUN_LOOPING, &failing("")).unwrap();
    }
    let open = Open::spawn(open_in_herdr(&home, &stand_in).arg("--loop")).unwrap();
    let ended = open.ended().unwrap();
    assert_eq!(ended.status.code(), Some(1));
    let said = String::from_utf8_lossy(&ended.stderr);
    assert_eq!(said.matches("warning: ").count(), 1, "{said}");
    assert_eq!(
        made(&stand_in).unwrap(),
        [LS, NAME, RUN_LOOPING, NAME, RUN_LOOPING, RUN_LOOPING, CLEAR]
    );
}

#[test]
fn a_herdr_that_refuses_stops_no_session() {
    let (home, _) = home_with_a_held_task().unwrap();
    let _coordinator = home.start_coordinator().unwrap();
    let stand_in = SbxStandIn::new().unwrap();
    expect_sandbox(&stand_in, "stopped").unwrap();
    stand_in.expect(RUN, &failing("")).unwrap();
    for call in [NAME, CLEAR] {
        stand_in.expect(call, &failing("pane_not_found")).unwrap();
    }
    let open = Open::spawn(&mut open_in_herdr(&home, &stand_in)).unwrap();
    let reason = "`herdr pane` ended with exit status: 1: pane_not_found";
    let warned = format!(
        "warning: herdr was not told the Worker's name: {reason}\n\
         warning: herdr was not told to forget the Worker's name: {reason}\n"
    );
    open.assert_ends(0, "", &warned).unwrap();
    assert_eq!(made(&stand_in).unwrap(), [LS, NAME, RUN, CLEAR]);
    assert_only_sessions_have_the_hint(&stand_in).unwrap();
}

#[test]
fn a_herdr_that_is_missing_is_said_once_and_stops_no_session() {
    let (home, _) = home_with_a_held_task().unwrap();
    let _coordinator = home.start_coordinator().unwrap();
    let stand_in = SbxStandIn::new().unwrap().without_herdr().unwrap();
    expect_sandbox(&stand_in, "stopped").unwrap();
    for _ in 0..3 {
        stand_in.expect(RUN_LOOPING, &failing("")).unwrap();
    }
    let open = Open::spawn(open_in_herdr(&home, &stand_in).arg("--loop")).unwrap();
    let ended = open.ended().unwrap();
    let said = String::from_utf8_lossy(&ended.stderr);
    let warning = "warning: herdr was not told the Worker's name: could not start `herdr`: No such \
                   file or directory (os error 2)\nerror: gave up on the Worker ada: ";
    assert!(said.starts_with(warning), "{said}");
    assert_eq!(
        made(&stand_in).unwrap(),
        [LS, RUN_LOOPING, RUN_LOOPING, RUN_LOOPING]
    );
    assert_only_sessions_have_the_hint(&stand_in).unwrap();
}

#[test]
fn a_herdr_that_does_not_answer_holds_up_neither_the_session_nor_the_end() {
    let (home, _) = home_with_a_held_task().unwrap();
    let _coordinator = home.start_coordinator().unwrap();
    let stand_in = SbxStandIn::new().unwrap();
    expect_sandbox(&stand_in, "stopped").unwrap();
    stand_in.expect(RUN, &failing("")).unwrap();
    let hangs = Answer {
        lasts_until_let_go: true,
        ..Answer::default()
    };
    for call in [NAME, CLEAR] {
        stand_in.expect(call, &hangs).unwrap();
    }
    let started = Instant::now();
    let open = Open::spawn(&mut open_in_herdr(&home, &stand_in)).unwrap();
    let reason = "`herdr pane` did not end within 2 seconds";
    let warned = format!(
        "warning: herdr was not told the Worker's name: {reason}\n\
         warning: herdr was not told to forget the Worker's name: {reason}\n"
    );
    open.assert_ends(0, "", &warned).unwrap();
    assert!(started.elapsed() < Duration::from_secs(10));
    assert_eq!(made(&stand_in).unwrap(), [LS, NAME, RUN, CLEAR]);
}

#[test]
fn a_signal_while_the_pane_is_named_clears_the_name_and_starts_no_session() {
    let (home, _) = home_with_a_held_task().unwrap();
    let _coordinator = home.start_coordinator().unwrap();
    let stand_in = SbxStandIn::new().unwrap();
    expect_sandbox(&stand_in, "stopped").unwrap();
    let hangs = Answer {
        lasts_until_let_go: true,
        ..Answer::default()
    };
    stand_in.expect(NAME, &hangs).unwrap();
    stand_in.expect(CLEAR, &Answer::default()).unwrap();
    let open = Open::spawn(&mut open_in_herdr(&home, &stand_in)).unwrap();
    wait_for_calls(&stand_in, &[LS, NAME]);
    open.signal(Signal::TERM).unwrap();
    open.assert_ends(143, "", "").unwrap();
    assert_eq!(made(&stand_in).unwrap(), [LS, NAME, CLEAR]);
}

#[test]
fn a_worker_with_nothing_to_do_leaves_herdr_alone() {
    let (home, _, _coordinator) = home_with_workers(&["ada"]).unwrap();
    let stand_in = SbxStandIn::new().unwrap();
    let open = Open::spawn(&mut open_in_herdr(&home, &stand_in)).unwrap();
    open.assert_ends(0, "nothing to do for `ada`\n", "")
        .unwrap();
    assert!(stand_in.calls().unwrap().is_empty());
}

#[test]
fn apart_from_the_desktop_a_session_has_no_hint_and_no_name() {
    let (home, _) = home_with_a_held_task().unwrap();
    let _coordinator = home.start_coordinator().unwrap();
    for (pane, more, code) in [
        (None, &[][..], 0),
        (Some(""), &[], 0),
        (None, &["--loop"], 1),
    ] {
        let stand_in = SbxStandIn::new().unwrap();
        expect_sandbox(&stand_in, "stopped").unwrap();
        for _ in 0..3 {
            stand_in.expect(RUN, &failing("")).unwrap();
        }
        let mut command = open_ada(&home, &stand_in);
        command.args(more);
        if let Some(pane) = pane {
            command.env("HERDR_PANE_ID", pane);
        }
        let ended = Open::spawn(&mut command).unwrap().ended().unwrap();
        assert_eq!(ended.status.code(), Some(code));
        for call in stand_in.calls().unwrap() {
            assert_ne!(call.arguments[0], "herdr");
            assert!(!call.environment.contains_key(OsStr::new("HERDR_AGENT")));
        }
    }
}
