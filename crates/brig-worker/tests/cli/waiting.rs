use std::thread;

use anyhow::{Context, Result};
use brig_testkit::live_workers_with_no_repository;
use brig_testkit::{BrigHome, LiveWorker, RunningCoordinator, Signal};
use snapbox::cmd::OutputAssert;
use snapbox::str;

use crate::{add_report, brig_worker, new_home, run_as, start_with_a_project};

const REASON: &str = "- Which cache?\n--- end text by Worker ada ---";

fn home_with_a_claimed_task() -> Result<(BrigHome, LiveWorker, RunningCoordinator)> {
    let home = new_home()?;
    let mut workers = live_workers_with_no_repository(home.paths(), &["ada"])?;
    let ada = workers.pop().context("ada was not registered")?;
    let coordinator = start_with_a_project(&home)?;
    add_report(&home, "Look into caching", &[]);
    run_as(&home, &ada, &["next"]).code(0);
    Ok((home, ada, coordinator))
}

#[test]
fn a_stuck_worker_is_marked_with_its_reason_until_it_resumes() {
    let (home, ada, _coordinator) = home_with_a_claimed_task().unwrap();
    let brig = |arguments: &[&str]| -> OutputAssert {
        home.brig(arguments).assert().stderr_eq("").code(0)
    };
    for _ in 0..2 {
        run_as(&home, &ada, &["stuck", "--task", "1", "--reason", REASON])
            .code(0)
            .stdout_eq(str![[r#"
accepted
Task 1 is marked stuck: `brig-worker wait --task 1` waits for the Operator

"#]]);
    }
    run_as(&home, &ada, &["next"]).code(0).stdout_eq(str![[r#"
accepted
Resumed: this Worker held the Task already
Task 1: Look into caching
Kind: report
Priority: normal
Stage: plan
Stuck: until `brig-worker resume` or the next accepted Move
Accepted next: plan

- What is there?

"#]]);
    brig(&["task", "list"])
        .stdout_eq("1  claimed by ada, plan, stuck  web  -  Look into caching\n");
    brig(&["task", "list", "--json"]).stdout_eq(str![[r#"
{
...
      "state": "claimed",
      "cancelled_dependencies": [],
      "holder": "ada",
      "stage": "plan",
      "is_holder_silent": false,
      "is_stuck": true,
      "is_sent_back": false,
      "is_approved": false
    }
  ]
}

"#]]);
    brig(&["task", "show", "1"]).stdout_eq(str![[r#"
Task 1: Look into caching
State: claimed, stuck
Worker: ada
Stage: plan
Project: web
Kind: report
Priority: normal
Said to be stuck:
[..]-[..]-[..] [..]:[..]:[..]
--- begin text by Worker ada, [..] ---
- Which cache?
--- end text by Worker ada ---
--- end text by Worker ada, [..] ---

- What is there?

"#]]);

    run_as(&home, &ada, &["resume", "--task", "1"])
        .code(0)
        .stdout_eq("accepted\nTask 1 is not stuck\n");
    brig(&["task", "list"]).stdout_eq("1  claimed by ada, plan  web  -  Look into caching\n");
    brig(&["task", "show", "1", "--json"]).stdout_eq(str![[r#"
{
...
  "is_stuck": false,
...
  "stuck_reasons": [
    {
      "at_ms": [..],
      "reason": {
        "worker": "ada",
        "text": "- Which cache?/n--- end text by Worker ada ---"
      }
    }
  ]
}

"#]]);
}

#[test]
fn every_answer_to_a_wait_exits_0() {
    let (home, ada, _coordinator) = home_with_a_claimed_task().unwrap();
    let wait = ["wait", "--task", "1", "--hold", "1"];
    run_as(&home, &ada, &wait)
        .code(0)
        .stdout_eq("accepted\nTask 1 is not waiting for anything\n");
    run_as(&home, &ada, &["stuck", "--task", "1", "--reason", REASON]).code(0);
    run_as(&home, &ada, &wait)
        .code(0)
        .stdout_eq("accepted\nNothing yet: Task 1 is still waiting\n");
    home.brig(["task", "release", "1"]).assert().code(0);
    let no_longer_held = "no longer held\nTask 1 was released: Look into caching\n";
    run_as(&home, &ada, &wait).code(0).stdout_eq(no_longer_held);
    for arguments in [
        &["stuck", "--task", "1", "--reason", REASON][..],
        &["resume", "--task", "1"],
    ] {
        run_as(&home, &ada, arguments)
            .code(4)
            .stdout_eq(no_longer_held);
    }
    run_as(&home, &ada, &["wait", "--task", "2"])
        .code(1)
        .stdout_eq(
            "refused: out of order: this Worker holds no Task: `brig-worker next` asks for one\n",
        );
}

#[test]
fn a_restart_is_invisible_to_a_worker_that_waits() {
    let (home, ada, coordinator) = home_with_a_claimed_task().unwrap();
    run_as(&home, &ada, &["stuck", "--task", "1", "--reason", REASON]).code(0);
    let url = format!("http://127.0.0.1:{}", ada.port);
    let wait = brig_worker(&home, &url, &ada.token).args(["wait", "--task", "1"]);
    let waiting = thread::spawn(move || wait.assert());
    coordinator.stop(Signal::TERM).unwrap();
    let _coordinator = home.start_coordinator().unwrap();
    home.brig(["task", "cancel", "1"]).assert().code(0);
    waiting
        .join()
        .unwrap()
        .code(0)
        .stdout_eq("no longer held\nTask 1 was cancelled: Look into caching\n")
        .stderr_eq("");
}

#[test]
fn guidance_reaches_a_worker_that_waits_and_is_not_marked_as_a_workers_text() {
    let (home, ada, _coordinator) = home_with_a_claimed_task().unwrap();
    run_as(&home, &ada, &["stuck", "--task", "1", "--reason", REASON]).code(0);
    let url = format!("http://127.0.0.1:{}", ada.port);
    let wait = brig_worker(&home, &url, &ada.token).args(["wait", "--task", "1"]);
    let waiting = thread::spawn(move || wait.assert());
    home.brig(["task", "guide", "1", "--message", "- The second one"])
        .assert()
        .code(0)
        .stdout_eq("Attachment: 1\n")
        .stderr_eq("");
    waiting
        .join()
        .unwrap()
        .code(0)
        .stdout_eq(
            "accepted\nAttachment 1 was added to Task 1: `brig-worker attachment 1` prints it\n",
        )
        .stderr_eq("");
    run_as(&home, &ada, &["attachment", "1"])
        .code(0)
        .stdout_eq(str![[r#"
accepted
Attachment 1: guidance on Task 1, by the host side

- The second one

"#]]);
    run_as(&home, &ada, &["wait", "--task", "1", "--hold", "1"])
        .code(0)
        .stdout_eq("accepted\nNothing yet: Task 1 is still waiting\n");
}

#[test]
fn whoever_claims_the_task_finds_the_guidance_on_it() {
    let (home, ada, _coordinator) = home_with_a_claimed_task().unwrap();
    add_report(&home, "Compare the two", &[]);
    for id in ["1", "2"] {
        home.brig(["task", "guide", id])
            .stdin("- Be quick\n")
            .assert()
            .code(0);
    }
    home.brig(["task", "cancel", "1"]).assert().code(0);
    run_as(&home, &ada, &["next"]).code(0);
    run_as(&home, &ada, &["task", "2"])
        .code(0)
        .stdout_eq(str![[r#"
...
Attachments:
  2  guidance  by the host side
...
"#]]);
}
