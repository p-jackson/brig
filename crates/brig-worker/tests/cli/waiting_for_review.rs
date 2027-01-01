use std::process::{Child, Stdio};
use std::thread::sleep;
use std::time::{Duration, Instant};

use anyhow::{Result, ensure};
use brig_testkit::{Answer, SbxStandIn, Signal, apart_from_the_desktop, built_program};
use rustix::process::{Pid, kill_process};

use crate::implement::Builder;
use crate::verdict::verdict_on;

const PATIENCE: Duration = Duration::from_secs(20);
const LS: &[&str] = &["ls", "--json"];
const RUN: &[&str] = &["run", "--name", "brig-brig-1"];
const RUN_IN_A_LOOP: &[&str] = &["run", "--name", "brig-brig-1", "--", "/brig-work"];
const PKILL: &[&str] = &["exec", "brig-brig-1", "pkill", "-TERM", "-x", "claude"];
const STOP: &[&str] = &["stop", "brig-brig-1"];

struct Open {
    child: Child,
    stand_in: SbxStandIn,
}

impl Open {
    fn start(builder: &Builder, more: &[&str], sessions: &[Answer]) -> Result<Self> {
        let stand_in = SbxStandIn::new()?;
        let listing = r#"[{ "name": "brig-brig-1", "status": "stopped" }]"#;
        let listing = Answer {
            stdout: listing.into(),
            ..Answer::default()
        };
        stand_in.expect(LS, &listing)?;
        for session in sessions {
            stand_in.expect(RUN, session)?;
        }
        let home = &builder.agent.home;
        let child = apart_from_the_desktop(built_program("brig", "brig")?)
            .args(["worker", "open", "brig-1"])
            .args(more)
            .envs(stand_in.environment())
            .env("BRIG_HOME", home.path())
            .env("HOME", home.path())
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()?;
        Ok(Self { child, stand_in })
    }

    fn made(&self) -> Result<Vec<Vec<String>>> {
        let calls = self.stand_in.calls()?.into_iter();
        let calls = calls.map(|call| {
            let words = call.arguments.iter();
            words.map(|word| word.to_string_lossy().into()).collect()
        });
        Ok(calls.collect())
    }

    fn waits_for(&self, calls: &[&[&str]]) -> Result<()> {
        let deadline = Instant::now() + PATIENCE;
        while self.made()?.len() < calls.len() {
            let made = self.made()?;
            ensure!(Instant::now() < deadline, "only {made:?} are made");
            sleep(Duration::from_millis(10));
        }
        assert_eq!(self.made()?, calls);
        Ok(())
    }

    fn expect_the_end(&self) -> Result<()> {
        self.stand_in.expect(PKILL, &Answer::default())?;
        self.stand_in.expect(STOP, &Answer::default())
    }

    fn end(&mut self) -> Result<Option<i32>> {
        kill_process(Pid::from_child(&self.child), Signal::TERM)?;
        Ok(self.child.wait()?.code())
    }
}

impl Drop for Open {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn until_it_is_ended() -> Answer {
    Answer {
        lasts_until_call: PKILL.iter().map(Into::into).collect(),
        ..Answer::default()
    }
}

#[test]
fn a_session_stays_when_its_task_begins_to_wait_and_is_started_for_one_that_waits() {
    let (builder, commits) = Builder::has_high_risk_and_no_checks_on_api().unwrap();
    let verdict = verdict_on(&commits, "review-first");
    for is_waiting in [false, true] {
        let mut open = Open::start(&builder, &[], &[until_it_is_ended()]).unwrap();
        open.waits_for(&[LS, RUN]).unwrap();
        if !is_waiting {
            builder.recommends(&verdict).unwrap().code(0);
        }
        sleep(Duration::from_millis(300));
        assert!(open.child.try_wait().unwrap().is_none());
        open.waits_for(&[LS, RUN]).unwrap();
        open.expect_the_end().unwrap();
        assert_eq!(open.end().unwrap(), Some(143));
        open.waits_for(&[LS, RUN, PKILL, STOP]).unwrap();
    }
}

#[test]
fn a_loop_keeps_a_waiting_task_through_its_sessions_and_ends_them_when_it_is_cancelled() {
    let (builder, commits) = Builder::has_high_risk_and_no_checks_on_api().unwrap();
    let ends_by_itself = Answer {
        lasts_until_let_go: true,
        ..Answer::default()
    };
    let sessions = [ends_by_itself, until_it_is_ended()];
    let mut open = Open::start(&builder, &["--loop"], &sessions).unwrap();
    open.waits_for(&[LS, RUN_IN_A_LOOP]).unwrap();
    let verdict = verdict_on(&commits, "review-first");
    builder.recommends(&verdict).unwrap().code(0);
    sleep(Duration::from_millis(300));
    open.waits_for(&[LS, RUN_IN_A_LOOP]).unwrap();
    open.stand_in.let_go().unwrap();
    let calls = [LS, RUN_IN_A_LOOP, RUN_IN_A_LOOP];
    open.waits_for(&calls).unwrap();
    let listed = builder.brig(&["task", "list", "--state", "waiting-for-review"]);
    listed.stdout_eq("1  waiting-for-review, held by brig-1  web  brig  Cache the answers\n");

    open.expect_the_end().unwrap();
    builder.brig(&["task", "cancel", "1"]);
    let calls = [&calls[..], &[PKILL, STOP]].concat();
    open.waits_for(&calls).unwrap();
    assert_eq!(open.end().unwrap(), Some(143));
}
