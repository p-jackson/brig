use std::fs;

use brig_testkit::live_workers_with_no_repository;
use snapbox::str;

use crate::{add_report, new_home, run_as, start_with_a_project};

#[test]
fn a_worker_whose_task_is_released_and_then_cancelled_is_told_and_is_free_for_another() {
    let home = new_home().unwrap();
    let workers = live_workers_with_no_repository(home.paths(), &["ada", "grace"]).unwrap();
    let [ada, grace] = &workers[..] else {
        panic!("there are two Workers");
    };
    let _coordinator = start_with_a_project(&home).unwrap();
    add_report(&home, "Look into caching", &["--priority", "high"]);
    add_report(&home, "Compare the two", &[]);
    let plan = home.path().join("plan.md");
    fs::write(&plan, "- Read the code\n").unwrap();
    let attach = ["attach", "--task", "1", "--label", "plan"];
    let attach = [&attach[..], &[plan.to_str().unwrap()]].concat();
    let make_the_plan_move = ["plan", "--task", "1", "--plan", "1"];
    run_as(&home, ada, &["next"]).code(0);
    run_as(&home, ada, &attach).code(0);
    run_as(&home, ada, &make_the_plan_move).code(0);

    let brig = |arguments: &[&str]| home.brig(arguments).assert().stderr_eq("").code(0);
    brig(&["task", "release", "1", "--reason", "Start over"]).stdout_eq("");
    for arguments in [
        &attach[..],
        &make_the_plan_move,
        &["report", "--task", "1", "--report", "1"],
        &["task", "1"],
    ] {
        run_as(&home, ada, arguments)
            .code(4)
            .stdout_eq("no longer held\nTask 1 was released: Look into caching\n");
    }
    run_as(&home, ada, &["task", "2"]).code(1).stdout_eq(
        "refused: out of order: this Worker holds no Task: `brig-worker next` asks for one\n",
    );
    run_as(&home, ada, &["check-in"])
        .code(0)
        .stdout_eq(str![[r#"
accepted
Holds no Task
Task 1 was released: Look into caching

"#]]);

    run_as(&home, grace, &["next"]).code(0).stdout_eq(str![[r#"
accepted
Newly claimed: the reset ran, and [HOME]/agent/workspace is empty
Task 1: Look into caching
Kind: report
Priority: high
Stage: plan
...
"#]]);
    run_as(&home, grace, &["attachment", "1"])
        .code(0)
        .stdout_eq(str![[r#"
accepted
Attachment 1: plan on Task 1
--- begin text by Worker ada, [..] ---
- Read the code
--- end text by Worker ada, [..] ---

"#]]);
    brig(&["task", "cancel", "1"]).stdout_eq("");
    run_as(&home, grace, &attach)
        .code(4)
        .stdout_eq("no longer held\nTask 1 was cancelled: Look into caching\n");
    run_as(&home, grace, &["next"]).code(0).stdout_eq(str![[r#"
accepted
Newly claimed: the reset ran, and [HOME]/agent/workspace is empty
Task 2: Compare the two
...
"#]]);
    run_as(&home, grace, &make_the_plan_move)
        .code(1)
        .stdout_eq("refused: not allowed: this Worker may not name that Task or Attachment\n");
    brig(&["task", "history", "1"]).stdout_eq(str![[r#"
[..]  socket  added Task 1 to Project web: Look into caching
[..]  socket  released Task 1 from ada: Start over
[..]  socket  cancelled Task 1, held by grace

"#]]);
}
