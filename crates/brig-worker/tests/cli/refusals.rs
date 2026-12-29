use std::fs;

use anyhow::{Context, Result};
use brig_testkit::{BrigHome, RunningCoordinator, Signal, live_workers_with_no_repository};
use snapbox::str;

use crate::{add_report, brig_worker, new_home, run_as, start_with_a_project};

fn start_and_refuse_two_workers(home: &BrigHome) -> Result<RunningCoordinator> {
    let workers = live_workers_with_no_repository(home.paths(), &["ada", "grace"])?;
    let ada = workers.first().context("ada is a Worker")?;
    let grace = workers.last().context("grace is a Worker")?;
    let coordinator = start_with_a_project(home)?;
    add_report(home, "Look into caching", &[]);
    let url = format!("http://127.0.0.1:{}", grace.port);
    for _ in 0..2 {
        let with_a_token_of_another = brig_worker(home, &url, &ada.token).arg("hello");
        with_a_token_of_another.assert().code(1);
    }
    run_as(home, ada, &["next"]).code(0);
    run_as(home, ada, &["task", "4242"]).code(1);
    let plan = home.path().join("plan.md");
    let path = plan.to_str().context("the path is UTF-8")?;
    let attach = ["attach", "--task", "1", "--label", "plan", path];
    fs::write(&plan, "- How")?;
    run_as(home, ada, &attach).code(0);
    run_as(home, ada, &["report", "--task", "1", "--report", "1"]).code(1);
    fs::write(&plan, " ")?;
    run_as(home, ada, &attach).code(1);
    Ok(coordinator)
}

#[test]
fn what_each_worker_was_refused_is_listed_and_kept_over_a_restart() {
    let home = new_home().unwrap();
    let coordinator = start_and_refuse_two_workers(&home).unwrap();
    let listed = str![[r#"
ada    boundary  malformed     1  [..]  [..]  AddAttachment: a field does not hold what it should: `text`
ada    boundary  not-allowed   1  [..]  [..]  GetTask: this Worker may not name that Task or Attachment
ada    loop      out-of-order  1  [..]  [..]  Report: the Stage of the Task does not accept this Move (Task 1)
grace  boundary  identity      2  [..]  [..]  Hello

"#]];
    home.brig(["refusal", "list"])
        .assert()
        .code(0)
        .stdout_eq(listed.clone())
        .stderr_eq("");
    coordinator.stop(Signal::TERM).unwrap();
    let _coordinator = home.start_coordinator().unwrap();
    home.brig(["refusal", "list"])
        .assert()
        .code(0)
        .stdout_eq(listed);
}

#[test]
fn json_holds_the_same() {
    let home = new_home().unwrap();
    let _coordinator = start_and_refuse_two_workers(&home).unwrap();
    home.brig(["refusal", "list", "--json"])
        .assert()
        .code(0)
        .stdout_eq(str![[r#"
{
  "refusals": [
    {
      "worker": "ada",
      "group": "boundary",
      "kind": "malformed",
      "count": 1,
      "first_at_ms": [..],
      "last_at_ms": [..],
      "is_seen": false,
      "call": "AddAttachment",
      "reason": "a field does not hold what it should",
      "field": "text"
    },
    {
      "worker": "ada",
      "group": "boundary",
      "kind": "not-allowed",
      "count": 1,
      "first_at_ms": [..],
      "last_at_ms": [..],
      "is_seen": false,
      "call": "GetTask",
      "reason": "this Worker may not name that Task or Attachment"
    },
    {
      "worker": "ada",
      "group": "loop",
      "kind": "out-of-order",
      "count": 1,
      "first_at_ms": [..],
      "last_at_ms": [..],
      "is_seen": false,
      "call": "Report",
      "reason": "the Stage of the Task does not accept this Move",
      "task_id": 1
    },
    {
      "worker": "grace",
      "group": "boundary",
      "kind": "identity",
      "count": 2,
      "first_at_ms": [..],
      "last_at_ms": [..],
      "is_seen": false,
      "call": "Hello"
    }
  ]
}

"#]])
        .stderr_eq("");
}

#[test]
fn a_check_in_that_finds_no_coordinator_is_not_tried_again() {
    let home = new_home().unwrap();
    let workers = live_workers_with_no_repository(home.paths(), &["ada"]).unwrap();
    let url = format!("http://127.0.0.1:{}", workers[0].port);
    brig_worker(&home, &url, &workers[0].token)
        .arg("check-in")
        .assert()
        .code(3)
        .stdout_eq("");
}
