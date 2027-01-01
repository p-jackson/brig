use brig_testkit::{live_workers_with_no_repository, worker_holding_a_pull_request_task};
use snapbox::str;

use crate::{add_report, new_home, run_as, start_with_a_project};

const NO_TASK: &str =
    "refused: out of order: this Worker holds no Task: `brig-worker next` asks for one\n";

#[test]
fn a_worker_that_holds_a_task_reads_its_project() {
    let home = new_home().unwrap();
    let workers = live_workers_with_no_repository(home.paths(), &["ada", "grace"]).unwrap();
    let (ada, grace) = (&workers[0], &workers[1]);
    let _coordinator = start_with_a_project(&home).unwrap();
    add_report(&home, "Look into caching", &["--ticket", "ENG-1"]);
    add_report(
        &home,
        "Compare the two",
        &["--priority", "high", "--depends-on", "1"],
    );
    run_as(&home, ada, &["tasks"]).code(1).stdout_eq(NO_TASK);
    run_as(&home, ada, &["task", "1"])
        .code(1)
        .stdout_eq(NO_TASK);

    run_as(&home, ada, &["next"]).code(0).stdout_eq(str![[r#"
accepted
Newly claimed: [..]
Task 1: Look into caching
...
"#]]);
    run_as(&home, grace, &["next"]).code(0).stdout_eq(str![[r#"
accepted
There is no Task for this Worker now

"#]]);
    run_as(&home, ada, &["check-in"]).code(0).stdout_eq("");
    run_as(&home, ada, &["tasks"]).code(0).stdout_eq(str![[r#"
accepted
ID  STATE    HELD BY  KIND    REPOSITORY  PRIORITY  TICKET  DEPENDS ON  TITLE
1   claimed  ada      report  -           normal    ENG-1   -           Look into caching
2   blocked  -        report  -           high      -       1           Compare the two

"#]]);
    run_as(&home, ada, &["task", "1"])
        .code(0)
        .stdout_eq(str![[r#"
accepted
Held by this Worker: yes
Task 1: Look into caching
Kind: report
Priority: normal
Ticket: ENG-1
State: claimed
Held by: ada

- What is there?

"#]]);
    run_as(&home, ada, &["task", "2"])
        .code(0)
        .stdout_eq(str![[r#"
accepted
Held by this Worker: no
Task 2: Compare the two
Kind: report
Priority: high
State: blocked
Depends on: 1

- What is there?

"#]]);
    run_as(&home, ada, &["task", "3"])
        .code(1)
        .stdout_eq("refused: not allowed: this Worker may not name that Task or Attachment\n");
}

#[test]
fn the_host_side_sees_who_holds_a_task() {
    let home = new_home().unwrap();
    let ada = &live_workers_with_no_repository(home.paths(), &["ada"]).unwrap()[0];
    let _coordinator = start_with_a_project(&home).unwrap();
    add_report(&home, "Look into caching", &["--ticket", "ENG-1"]);
    add_report(&home, "Compare the two", &["--depends-on", "1"]);
    run_as(&home, ada, &["next"]).code(0);
    home.brig(["task", "list"])
        .assert()
        .code(0)
        .stdout_eq(str![[r#"
1  claimed by ada, plan  web  -  Look into caching
2  blocked               web  -  Compare the two

"#]]);
    home.brig(["task", "show", "1"])
        .assert()
        .code(0)
        .stdout_eq(str![[r#"
Task 1: Look into caching
State: claimed
Worker: ada
Stage: plan
Project: web
Kind: report
Priority: normal
Ticket: ENG-1

- What is there?

"#]]);
    home.brig(["task", "list", "--state", "claimed", "--json"])
        .assert()
        .code(0)
        .stdout_eq(str![[r#"
{
  "tasks": [
    {
      "id": 1,
      "project": "web",
      "kind": "report",
      "title": "Look into caching",
      "ticket": "ENG-1",
      "is_part_of_ticket": false,
      "priority": "normal",
      "depends_on": [],
      "state": "claimed",
      "cancelled_dependencies": [],
      "holder": "ada",
      "stage": "plan",
      "is_holder_silent": false,
      "is_stuck": false,
      "is_sent_back": false,
      "is_approved": false
    }
  ]
}

"#]]);
}

#[test]
fn a_worker_sees_which_repository_a_task_is_worked_in() {
    let home = new_home().unwrap();
    let worker = &worker_holding_a_pull_request_task(home.paths()).unwrap();
    let _coordinator = home.start_coordinator().unwrap();
    add_report(&home, "Look into caching", &[]);
    run_as(&home, worker, &["tasks"])
        .code(0)
        .stdout_eq(str![[r#"
accepted
ID  STATE    HELD BY  KIND          REPOSITORY  PRIORITY  TICKET  DEPENDS ON  TITLE
1   claimed  brig-1   pull-request  brig        normal    -       -           Cache the answers
2   ready    -        report        -           normal    -       -           Look into caching

"#]]);
    run_as(&home, worker, &["task", "1"])
        .code(0)
        .stdout_eq(str![[r#"
accepted
Held by this Worker: yes
Task 1: Cache the answers
Kind: pull-request
Repository: brig
Priority: normal
State: claimed
Held by: brig-1

- For a minute

"#]]);
}
