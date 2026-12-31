use std::fs;
use std::time::Duration;

use anyhow::Result;
use brig_testkit::{BrigHome, RunningCoordinator, build_scenario};
use snapbox::cmd::OutputAssert;
use snapbox::str;

use crate::new_home;

const REPORT: [&str; 6] = ["task", "add", "--project", "web", "--kind", "report"];

fn home_with_projects() -> Result<(BrigHome, RunningCoordinator)> {
    let home = new_home()?;
    let coordinator = home.start_coordinator()?;
    add_projects(&home);
    Ok((home, coordinator))
}

fn add_projects(home: &BrigHome) {
    for name in ["web", "api"] {
        home.brig(["project", "add", name]).assert().code(0);
    }
}

fn add_report(home: &BrigHome, more: &[&str]) -> OutputAssert {
    home.brig(REPORT).args(more).assert()
}

fn home_with_tasks() -> Result<(BrigHome, RunningCoordinator)> {
    let (home, coordinator) = home_with_projects()?;
    add_tasks(&home)?;
    Ok((home, coordinator))
}

fn add_tasks(home: &BrigHome) -> Result<()> {
    add_report(home, &["--title", "Look into caching", "--ticket", "ENG-1"]).code(0);
    home.brig(["task", "add", "--project", "api", "--kind", "report"])
        .args(["--title", "List the endpoints", "--description", "All."])
        .assert()
        .code(0);
    let file = home.path().join("why.md");
    fs::write(&file, "- Which is faster?\n- Why?\n")?;
    home.brig(REPORT)
        .args(["--title", "Compare the two", "--ticket", "owner/repo#12"])
        .args(["--part-of", "--min-risk", "high", "--priority", "high"])
        .args(["--depends-on", "1", "--description-file"])
        .arg(file)
        .assert()
        .code(0)
        .stdout_eq("3\n")
        .stderr_eq("");
    Ok(())
}

#[test]
fn adding_a_task_prints_its_id_and_ids_are_shared_by_every_project() {
    let (home, _coordinator) = home_with_projects().unwrap();
    for (id, project) in [("1\n", "web"), ("2\n", "api"), ("3\n", "web")] {
        home.brig(["task", "add", "--project", project, "--kind", "report"])
            .args(["--title", "Look", "--description", "- A list"])
            .assert()
            .code(0)
            .stdout_eq(id)
            .stderr_eq("");
    }
}

#[test]
fn the_list_shows_where_each_task_stands() {
    let (home, _coordinator) = home_with_tasks().unwrap();
    let list = |more: &[&str]| home.brig(["task", "list"]).args(more).assert().code(0);
    list(&[]).stdout_eq(str![[r#"
1  ready    web  -  Look into caching
2  ready    api  -  List the endpoints
3  blocked  web  -  Compare the two

"#]]);
    list(&["--project", "web", "--state", "ready"]).stdout_eq(str![[r#"
1  ready  web  -  Look into caching

"#]]);
    list(&["--state", "blocked"]).stdout_eq(str![[r#"
3  blocked  web  -  Compare the two

"#]]);
    list(&["--state", "complete"]).stdout_eq("");
    list(&["--project", "web", "--json"]).stdout_eq(str![[r#"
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
      "state": "ready",
      "cancelled_dependencies": []
    },
    {
      "id": 3,
      "project": "web",
      "kind": "report",
      "title": "Compare the two",
      "ticket": "owner/repo#12",
      "is_part_of_ticket": true,
      "minimum_risk": "high",
      "priority": "high",
      "depends_on": [
        1
      ],
      "state": "blocked",
      "cancelled_dependencies": []
    }
  ]
}

"#]]);
}

#[test]
fn a_task_that_ended_two_weeks_ago_is_listed_only_with_all() {
    let home = new_home().unwrap();
    let mut coordinator = home.start_coordinator_with_set_clock().unwrap();
    add_projects(&home);
    add_tasks(&home).unwrap();
    home.brig(["task", "cancel", "1"]).assert().code(0);
    let list = |more: &[&str]| home.brig(["task", "list"]).args(more).assert().code(0);
    let everything = str![[r#"
1  cancelled                    web  -  Look into caching
2  ready                        api  -  List the endpoints
3  blocked by cancelled Task 1  web  -  Compare the two

"#]];
    let almost_two_weeks = Duration::from_mins(14 * 24 * 60 - 1);
    coordinator.pass(almost_two_weeks).unwrap();
    list(&[]).stdout_eq(everything.clone());
    coordinator.pass(Duration::from_mins(2)).unwrap();
    list(&[]).stdout_eq(str![[r#"
2  ready                        api  -  List the endpoints
3  blocked by cancelled Task 1  web  -  Compare the two

"#]]);
    list(&["--all"]).stdout_eq(everything);
    list(&["--state", "cancelled"]).stdout_eq("");
    list(&["--state", "cancelled", "--all"]).stdout_eq(str![[r#"
1  cancelled  web  -  Look into caching

"#]]);
}

#[test]
fn one_task_is_shown_with_what_it_depends_on() {
    let (home, _coordinator) = home_with_tasks().unwrap();
    let show = |more: &[&str]| home.brig(["task", "show"]).args(more).assert().code(0);
    show(&["1"]).stdout_eq(str![[r#"
Task 1: Look into caching
State: ready
Project: web
Kind: report
Priority: normal
Ticket: ENG-1

"#]]);
    show(&["3"]).stdout_eq(str![[r#"
Task 3: Compare the two
State: blocked
Project: web
Kind: report
Priority: high
Minimum Risk Level: high
Ticket: part of owner/repo#12
Depends on:
  1  ready  Look into caching

- Which is faster?
- Why?

"#]]);
    show(&["3", "--json"]).stdout_eq(str![[r#"
{
  "id": 3,
  "project": "web",
  "kind": "report",
  "title": "Compare the two",
  "ticket": "owner/repo#12",
  "is_part_of_ticket": true,
  "minimum_risk": "high",
  "priority": "high",
  "depends_on": [
    1
  ],
  "state": "blocked",
  "cancelled_dependencies": [],
  "description": "- Which is faster?/n- Why?/n",
  "dependencies": [
    {
      "id": 1,
      "title": "Look into caching",
      "state": "ready"
    }
  ],
  "changes": [],
  "dropped_changes": [],
  "pull_requests": [],
  "attachments": [],
  "stuck_reasons": []
}

"#]]);
}

#[test]
fn a_task_has_its_own_history() {
    let (home, _coordinator) = home_with_tasks().unwrap();
    home.brig(["project", "rename", "web", "site"])
        .assert()
        .code(0);
    home.brig(["task", "history", "3"])
        .assert()
        .code(0)
        .stdout_eq(str![[r#"
[..]  socket  added Task 3 to Project web: Compare the two

"#]]);
    home.brig(["task", "history", "3", "--json"])
        .assert()
        .code(0)
        .stdout_eq(str![[r#"
{
  "changes": [
    {
      "at_ms": [..],
      "door": "socket",
      "kind": "task_added",
      "task_id": 3,
      "project": "web",
      "title": "Compare the two"
    }
  ]
}

"#]]);
    home.brig(["coordinator", "history"])
        .assert()
        .code(0)
        .stdout_eq(str![[r#"
[..]  socket  created Project web
[..]  socket  created Project api
[..]  socket  added Task 1 to Project web: Look into caching
[..]  socket  added Task 2 to Project api: List the endpoints
[..]  socket  added Task 3 to Project web: Compare the two
[..]  socket  renamed Project web to site

"#]]);
}

#[test]
fn a_refusal_says_why_and_adds_nothing() {
    let (home, _coordinator) = home_with_projects().unwrap();
    let look = ["--title", "Look", "--description", "Why?"];
    home.brig(["task", "add", "--project", "wbe", "--kind", "report"])
        .args(look)
        .assert()
        .code(1)
        .stdout_eq("")
        .stderr_eq(str![[r#"
error: the Coordinator refused: there is no Project named `wbe`

"#]]);
    home.brig(["task", "add", "--project", "web", "--kind", "pull-request"])
        .args(look)
        .assert()
        .code(1)
        .stdout_eq("")
        .stderr_eq(str![[r#"
error: the Coordinator refused: `repository` is missing: a pull-request Task names the one it is worked in

"#]]);
    let refused = |more: &[&str]| add_report(&home, more).code(1).stdout_eq("");
    refused(&["--title", "Look"]).stderr_eq(str![[r#"
error: the Coordinator refused: `description` is missing: a Task with no Ticket needs one

"#]]);
    refused(&["--title", "Look", "--ticket", "#12"]).stderr_eq(str![[r#"
error: the Coordinator refused: `ticket` is not a Ticket identifier: write `ENG-123` for Linear or `owner/repo#12` for GitHub

"#]]);
    refused(&["--title", "Look", "--description", "Why?", "--part-of"]).stderr_eq(str![[r#"
error: the Coordinator refused: `is_part_of_ticket` is set and there is no `ticket`

"#]]);
    refused(&["--title", "Look", "--ticket", "ENG-1", "--repo", "brig"]).stderr_eq(str![[r#"
error: the Coordinator refused: there is no Repository named `brig`

"#]]);
    refused(&["--title", "Look", "--ticket", "ENG-1", "--depends-on", "7"]).stderr_eq(str![[r#"
error: the Coordinator refused: there is no Task 7

"#]]);
    refused(&["--title", "Look", "--description-file", "nowhere.md"]).stderr_eq(str![[r#"
error: could not read the description nowhere.md: No such file or directory (os error 2)

"#]]);
    home.brig(["task", "list"]).assert().code(0).stdout_eq("");
    for arguments in [["task", "show", "1"], ["task", "history", "1"]] {
        home.brig(arguments)
            .assert()
            .code(1)
            .stdout_eq("")
            .stderr_eq(str![[r#"
error: the Coordinator refused: there is no Task 1

"#]]);
    }
    home.brig(["task", "attachment", "1"])
        .assert()
        .code(1)
        .stdout_eq("")
        .stderr_eq(str![[r#"
error: the Coordinator refused: there is no Attachment 1

"#]]);
    home.brig(["task", "list", "--project", "wbe"])
        .assert()
        .code(1)
        .stdout_eq("")
        .stderr_eq(str![[r#"
error: the Coordinator refused: there is no Project named `wbe`

"#]]);
}

#[test]
fn a_cancelled_task_is_shown_with_its_reason_and_by_what_it_blocks() {
    let (home, _coordinator) = home_with_tasks().unwrap();
    let brig = |arguments: &[&str]| home.brig(arguments).assert().stderr_eq("").code(0);
    let reason = "We use none\nof them";
    brig(&["task", "cancel", "1", "--reason", reason]).stdout_eq("");
    brig(&["task", "cancel", "2"]).stdout_eq("");
    brig(&["task", "list"]).stdout_eq(str![[r#"
1  cancelled                    web  -  Look into caching
2  cancelled                    api  -  List the endpoints
3  blocked by cancelled Task 1  web  -  Compare the two

"#]]);
    brig(&["task", "list", "--state", "cancelled", "--project", "web"]).stdout_eq(str![[r#"
1  cancelled  web  -  Look into caching

"#]]);
    brig(&["task", "show", "1"]).stdout_eq(str![[r#"
Task 1: Look into caching
State: cancelled
Reason: We use none
of them
Project: web
...
"#]]);
    brig(&["task", "show", "1", "--json"]).stdout_eq(str![[r#"
{
...
  "state": "cancelled",
  "is_rejected": false,
  "cancelled_dependencies": [],
  "cancel_reason": "We use none/nof them",
...
}

"#]]);
    brig(&["task", "show", "3"]).stdout_eq(str![[r#"
Task 3: Compare the two
State: blocked by cancelled Task 1
...
Depends on:
  1  cancelled  Look into caching
...
"#]]);
    brig(&["task", "history", "1"]).stdout_eq(str![[r#"
[..]  socket  added Task 1 to Project web: Look into caching
[..]  socket  cancelled Task 1: We use none of them

"#]]);
    brig(&["task", "history", "2", "--json"]).stdout_eq(str![[r#"
{
  "changes": [
    {
      "at_ms": [..],
      "door": "socket",
      "kind": "task_added",
      "task_id": 2,
      "project": "api",
      "title": "List the endpoints"
    },
    {
      "at_ms": [..],
      "door": "socket",
      "kind": "task_cancelled",
      "task_id": 2
    }
  ]
}

"#]]);
    for (command, expected) in [
        ("cancel", "Task 1 is cancelled already, and that is final"),
        (
            "release",
            "Task 1 is cancelled, and only a claimed Task can be released",
        ),
    ] {
        home.brig(["task", command, "1"])
            .assert()
            .code(1)
            .stdout_eq("")
            .stderr_eq(format!("error: the Coordinator refused: {expected}\n"));
    }
}

#[test]
fn an_edit_changes_only_what_is_given_and_is_in_the_history() {
    let (home, _coordinator) = home_with_tasks().unwrap();
    let brig = |arguments: &[&str]| home.brig(arguments).assert().stderr_eq("").code(0);
    let edit = |more: &[&str]| {
        let edited = home.brig(["task", "edit", "3"]).args(more).assert();
        edited.stderr_eq("").stdout_eq("").code(0);
    };
    add_report(&home, &["--title", "Measure", "--ticket", "ENG-2"]).code(0);
    edit(&["--title", "Compare all three", "--priority", "low"]);
    edit(&["--depends-on", "4", "--no-depends-on", "1"]);
    let file = home.path().join("which.md");
    fs::write(&file, "- Which is smaller?\n").unwrap();
    edit(&["--description-file", file.to_str().unwrap()]);
    brig(&["task", "show", "3"]).stdout_eq(str![[r#"
Task 3: Compare all three
State: blocked
Project: web
Kind: report
Priority: low
Minimum Risk Level: high
Ticket: part of owner/repo#12
Depends on:
  4  ready  Measure

- Which is smaller?

"#]]);
    edit(&["--no-depends-on", "4", "--no-min-risk"]);
    edit(&["--no-ticket", "--no-part-of"]);
    edit(&["--ticket", "ENG-3", "--no-description"]);
    edit(&["--ticket", "ENG-3"]);
    brig(&["task", "show", "3"]).stdout_eq(str![[r#"
Task 3: Compare all three
State: ready
Project: web
Kind: report
Priority: low
Ticket: ENG-3

"#]]);
    brig(&["task", "history", "3"]).stdout_eq(str![[r#"
[..]  socket  added Task 3 to Project web: Compare the two
[..]  socket  edited Task 3
  Title before: Compare the two
  Title after: Compare all three
  Priority before: high
  Priority after: low
[..]  socket  edited Task 3
  Dependencies before: 1
  Dependencies after: 4
[..]  socket  edited Task 3
  Description before:
    - Which is faster?
    - Why?
  Description after: - Which is smaller?
[..]  socket  edited Task 3
  Minimum Risk Level before: high
  Minimum Risk Level after: none
  Dependencies before: 4
  Dependencies after: none
[..]  socket  edited Task 3
  Ticket before: owner/repo#12
  Ticket after: none
  Part of its Ticket before: yes
  Part of its Ticket after: no
[..]  socket  edited Task 3
  Ticket before: none
  Ticket after: ENG-3
  Description before: - Which is smaller?
  Description after: none

"#]]);
}

#[test]
fn an_edit_is_in_the_history_as_json() {
    let (home, _coordinator) = home_with_tasks().unwrap();
    home.brig(["task", "edit", "1", "--title", "Look again"])
        .args(["--part-of", "--min-risk", "medium", "--priority", "high"])
        .args(["--description", "- Which cache?"])
        .assert()
        .code(0);
    home.brig(["task", "edit", "3", "--no-depends-on", "1"])
        .assert()
        .code(0);
    let history = |id| {
        home.brig(["task", "history", id, "--json"])
            .assert()
            .code(0)
    };
    history("1").stdout_eq(str![[r#"
{
  "changes": [
    {
      "at_ms": [..],
      "door": "socket",
      "kind": "task_added",
      "task_id": 1,
      "project": "web",
      "title": "Look into caching"
    },
    {
      "at_ms": [..],
      "door": "socket",
      "kind": "task_edited",
      "task_id": 1,
      "title": {
        "before": "Look into caching",
        "after": "Look again"
      },
      "description": {
        "before": null,
        "after": "- Which cache?"
      },
      "is_part_of_ticket": {
        "before": false,
        "after": true
      },
      "minimum_risk": {
        "before": null,
        "after": "medium"
      },
      "priority": {
        "before": "normal",
        "after": "high"
      }
    }
  ]
}

"#]]);
    history("3").stdout_eq(str![[r#"
{
  "changes": [
    {
      "at_ms": [..],
      "door": "socket",
      "kind": "task_added",
      "task_id": 3,
      "project": "web",
      "title": "Compare the two"
    },
    {
      "at_ms": [..],
      "door": "socket",
      "kind": "task_edited",
      "task_id": 3,
      "depends_on": {
        "before": [
          1
        ],
        "after": []
      }
    }
  ]
}

"#]]);
}

#[test]
fn an_edit_that_is_refused_says_why() {
    let (home, _coordinator) = home_with_tasks().unwrap();
    home.brig(["task", "cancel", "2"]).assert().code(0);
    for (arguments, expected) in [
        (
            ["1", "--depends-on", "3"],
            "Task 1 cannot depend on Task 3: that makes a cycle",
        ),
        (
            ["2", "--title", "Look"],
            "Task 2 is cancelled already, and that is final",
        ),
        (["9", "--title", "Look"], "there is no Task 9"),
        (
            ["1", "--ticket", "#12"],
            "`ticket` is not a Ticket identifier: write `ENG-123` for Linear or `owner/repo#12` \
             for GitHub",
        ),
    ] {
        home.brig(["task", "edit"])
            .args(arguments)
            .assert()
            .code(1)
            .stdout_eq("")
            .stderr_eq(format!("error: the Coordinator refused: {expected}\n"));
    }

    let home = new_home().unwrap();
    build_scenario("held-task", home.paths()).unwrap();
    let _coordinator = home.start_coordinator().unwrap();
    home.brig(["task", "edit", "1", "--title", "Look"])
        .assert()
        .code(1)
        .stdout_eq("")
        .stderr_eq(str![[r#"
error: the Coordinator refused: Task 1 is claimed, and a claimed Task cannot be edited: release it first

"#]]);
}

#[test]
fn a_reason_may_start_with_a_bullet_and_is_never_a_flag() {
    let (home, _coordinator) = home_with_tasks().unwrap();
    for command in ["cancel", "release"] {
        home.brig(["task", command, "1", "--reason", "--json"])
            .assert()
            .code(2)
            .stdout_eq("")
            .stderr_eq(str![[r#"
error: invalid value '--json' for '--reason <TEXT>': it looks like a flag: put a space after the hyphen it starts with
...
"#]]);
    }
    home.brig(["task", "release", "1", "--reason", "- Start over"])
        .assert()
        .code(1)
        .stderr_eq(str![[r#"
error: the Coordinator refused: Task 1 is ready, and only a claimed Task can be released

"#]]);
    home.brig(["task", "cancel", "1", "--reason", "- A duplicate of 2"])
        .assert()
        .code(0)
        .stderr_eq("");
    home.brig(["task", "history", "1"])
        .assert()
        .code(0)
        .stdout_eq(str![[r#"
[..]  socket  added Task 1 to Project web: Look into caching
[..]  socket  cancelled Task 1: - A duplicate of 2

"#]]);
}

#[test]
fn a_silent_worker_is_marked_on_the_task_it_holds() {
    const MINUTE: Duration = Duration::from_secs(60);
    let home = new_home().unwrap();
    build_scenario("held-task", home.paths()).unwrap();
    let mut coordinator = home.start_coordinator_with_set_clock().unwrap();
    let list = || home.brig(["task", "list"]).assert().code(0);
    let heard = "1  claimed by ada, plan  web  -  Look into caching\n";
    let silent = "1  claimed by ada, plan, silent  web  -  Look into caching\n";
    list().stdout_eq(heard);
    coordinator.sleep(20 * MINUTE).unwrap();
    list().stdout_eq(heard);
    coordinator.pass(20 * MINUTE).unwrap();
    list().stdout_eq(silent);
    home.brig(["task", "show", "1"])
        .assert()
        .code(0)
        .stdout_eq(str![[r#"
Task 1: Look into caching
State: claimed
Worker: ada, silent
Stage: plan
Project: web
Kind: report
Priority: normal

- What is there?

"#]]);
    home.brig(["task", "show", "1", "--json"])
        .assert()
        .code(0)
        .stdout_eq(str![[r#"
{
...
  "state": "claimed",
  "cancelled_dependencies": [],
  "holder": "ada",
  "stage": "plan",
  "is_holder_silent": true,
...
"#]]);
    home.brig(["task", "list", "--json"])
        .assert()
        .code(0)
        .stdout_eq(str![[r#"
{
...
      "is_holder_silent": true,
      "is_stuck": false,
...
"#]]);

    drop(coordinator);
    let _coordinator = home.start_coordinator_with_set_clock().unwrap();
    list().stdout_eq(heard);
}

#[test]
fn guidance_is_listed_and_printed_as_the_host_sides_own() {
    let (home, _coordinator) = home_with_tasks().unwrap();
    let brig = |arguments: &[&str]| home.brig(arguments).assert().code(0).stderr_eq("");
    brig(&["task", "guide", "1", "--message", "- The second one"]).stdout_eq("Attachment: 1\n");
    home.brig(["task", "guide", "1"])
        .stdin("--fast\n\n- And why\n")
        .assert()
        .code(0)
        .stdout_eq("Attachment: 2\n")
        .stderr_eq("");
    brig(&["task", "show", "1"]).stdout_eq(str![[r#"
Task 1: Look into caching
State: ready
Project: web
Kind: report
Priority: normal
Ticket: ENG-1
Attachments:
  1  guidance  by the host side
  2  guidance  by the host side

"#]]);
    brig(&["task", "show", "1", "--json"]).stdout_eq(str![[r#"
{
...
  "attachments": [
    {
      "id": 1,
      "label": "guidance"
    },
    {
      "id": 2,
      "label": "guidance"
    }
  ],
...
"#]]);
    brig(&["task", "attachment", "2"]).stdout_eq(str![[r#"
Attachment 2: guidance on Task 1, by the host side

--fast

- And why

"#]]);
    brig(&["task", "attachment", "1", "--json"]).stdout_eq(str![[r#"
{
  "id": 1,
  "task_id": 1,
  "label": "guidance",
  "content": "- The second one"
}

"#]]);
    brig(&["task", "history", "1"]).stdout_eq(str![[r#"
[..]  socket  added Task 1 to Project web: Look into caching
[..]  socket  added guidance to Task 1: Attachment 1
[..]  socket  added guidance to Task 1: Attachment 2

"#]]);
    brig(&["task", "history", "1", "--json"]).stdout_eq(str![[r#"
{
...
      "kind": "guidance_added",
      "task_id": 1,
      "attachment_id": 1
...
"#]]);
}

#[test]
fn guidance_that_cannot_be_added_says_why() {
    let (home, _coordinator) = home_with_tasks().unwrap();
    home.brig(["task", "cancel", "2"]).assert().code(0);
    for (id, text, expected) in [
        ("1", "", "`text` is blank"),
        (
            "2",
            "- Late",
            "Task 2 is cancelled already, and that is final",
        ),
        ("9", "- Nobody", "there is no Task 9"),
    ] {
        home.brig(["task", "guide", id])
            .stdin(text)
            .assert()
            .code(1)
            .stdout_eq("")
            .stderr_eq(format!("error: the Coordinator refused: {expected}\n"));
    }
    home.brig(["task", "guide", "1", "--message", "--json"])
        .assert()
        .code(2)
        .stdout_eq("")
        .stderr_eq(str![[r#"
error: invalid value '--json' for '--message <TEXT>': it looks like a flag: give text that starts like this on stdin
...
"#]]);
}
