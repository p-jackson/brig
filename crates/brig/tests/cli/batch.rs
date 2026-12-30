use std::fs;

use anyhow::Result;
use brig_testkit::{BrigHome, RunningCoordinator};
use snapbox::cmd::OutputAssert;
use snapbox::str;

use crate::new_home;

const PLAN: &str = r#"
[[task]]
key = "compare"
project = "web"
kind = "report"
title = "Compare the caches"
description_file = "compare.md"
min_risk = "high"
priority = "low"
depends_on = ["list", 1]

[[task]]
key = "list"
project = "web"
kind = "report"
title = "List the caches"
ticket = "ENG-1"
part_of = true
"#;

fn home_with_a_task() -> Result<(BrigHome, RunningCoordinator)> {
    let home = new_home()?;
    let coordinator = home.start_coordinator()?;
    for name in ["web", "api"] {
        home.brig(["project", "add", name]).assert().code(0);
    }
    home.brig(["task", "add", "--project", "web", "--kind", "report"])
        .args(["--title", "Look", "--description", "Why?"])
        .assert()
        .code(0)
        .stdout_eq("1\n");
    fs::write(home.path().join("compare.md"), "Which is faster?\n")?;
    Ok((home, coordinator))
}

fn add_from_stdin(home: &BrigHome, batch: &str) -> OutputAssert {
    home.brig(["task", "add", "--file", "-"])
        .current_dir(home.path())
        .stdin(batch)
        .assert()
}

fn entry(key: &str, more: &str) -> String {
    format!(
        "[[task]]\nkey = \"{key}\"\nproject = \"web\"\nkind = \"report\"\ntitle = \"Look\"\n\
         ticket = \"ENG-1\"\n{more}\n"
    )
}

#[test]
fn a_batch_from_stdin_prints_each_key_with_its_id() {
    let (home, _coordinator) = home_with_a_task().unwrap();
    add_from_stdin(&home, PLAN)
        .code(0)
        .stdout_eq(str![[r#"
compare  2
list     3

"#]])
        .stderr_eq("");
    home.brig(["task", "show", "2"])
        .assert()
        .code(0)
        .stdout_eq(str![[r#"
Task 2: Compare the caches
State: blocked
Project: web
Kind: report
Priority: low
Minimum Risk Level: high
Depends on:
  1  ready  Look
  3  ready  List the caches

Which is faster?

"#]]);
    home.brig(["task", "show", "3"])
        .assert()
        .code(0)
        .stdout_eq(str![[r#"
Task 3: List the caches
State: ready
Project: web
Kind: report
Priority: normal
Ticket: part of ENG-1

"#]]);
    for (id, title) in [("2", "Compare the caches"), ("3", "List the caches")] {
        home.brig(["task", "history", id])
            .assert()
            .code(0)
            .stdout_eq(format!(
                "[..]  socket  added Task {id} to Project web: {title}\n"
            ));
    }
}

#[test]
fn a_batch_from_a_file_prints_json_and_so_does_one_task() {
    let (home, _coordinator) = home_with_a_task().unwrap();
    fs::write(home.path().join("plan.toml"), PLAN).unwrap();
    home.brig(["task", "add", "--file", "plan.toml", "--json"])
        .current_dir(home.path())
        .assert()
        .code(0)
        .stdout_eq(str![[r#"
{
  "tasks": [
    {
      "key": "compare",
      "id": 2
    },
    {
      "key": "list",
      "id": 3
    }
  ]
}

"#]]);
    home.brig(["task", "add", "--project", "web", "--kind", "report"])
        .args(["--title", "Look", "--ticket", "ENG-1", "--json"])
        .assert()
        .code(0)
        .stdout_eq(str![[r#"
{
  "tasks": [
    {
      "id": 4
    }
  ]
}

"#]]);
}

#[test]
fn a_refusal_names_the_entry_and_adds_none() {
    let (home, _coordinator) = home_with_a_task().unwrap();
    let refused = |more: &str| {
        let batch = entry("good", "") + &entry("bad", more);
        add_from_stdin(&home, &batch).code(1).stdout_eq("")
    };
    refused("depends_on = [7]").stderr_eq(str![[r#"
error: the Coordinator refused: Task `bad`: there is no Task 7

"#]]);
    refused("depends_on = [\"god\"]").stderr_eq(str![[r#"
error: the Coordinator refused: Task `bad`: `depends_on_keys` names `god`, which is the key of no Task of the call

"#]]);
    refused("depends_on = [\"good\", \"bad\"]").stderr_eq(str![[r#"
error: the Coordinator refused: Task `bad`: `depends_on_keys` makes a cycle: bad, bad

"#]]);
    refused("description = \"\"").stderr_eq(str![[r#"
error: the Coordinator refused: Task `bad`: `description` is not a description: a description is text of 1 to 65536 bytes

"#]]);
    refused("description_file = \"nowhere.md\"").stderr_eq(str![[r#"
error: Task `bad`: could not read the description nowhere.md: No such file or directory (os error 2)

"#]]);
    let twice = entry("good", "") + &entry("good", "");
    add_from_stdin(&home, &twice)
        .code(1)
        .stdout_eq("")
        .stderr_eq(str![[r#"
error: the Coordinator refused: Task `good`: `key` is that of another Task of the call too

"#]]);
    let too_many: String = (0..201).map(|n| entry(&format!("t{n}"), "")).collect();
    add_from_stdin(&home, &too_many)
        .code(1)
        .stdout_eq("")
        .stderr_eq(str![[r#"
error: the Coordinator refused: `tasks` holds 1 to 200 entries and not 201

"#]]);
    home.brig(["task", "list"])
        .assert()
        .code(0)
        .stdout_eq("1  ready  web  Look\n");
}

#[test]
fn a_batch_that_does_not_parse_is_bad_usage() {
    let home = new_home().unwrap();
    let bad = |batch: &str| add_from_stdin(&home, batch).code(2).stdout_eq("");
    bad(&entry("a", "part-of = true")).stderr_eq(str![[r#"
error: stdin is not a batch of Tasks: TOML parse error at line 7, column 1
  |
7 | part-of = true
  | ^^^^^^^
unknown field `part-of`, expected one of `key`, `project`, `kind`, `title`, `description`, `description_file`, `ticket`, `part_of`, `min_risk`, `priority`, `depends_on`, `follow_up`

"#]]);
    bad(&entry("a", "priority = \"urgent\"")).stderr_eq(str![[r#"
error: stdin is not a batch of Tasks: TOML parse error at line 7, column 12
  |
7 | priority = "urgent"
  |            ^^^^^^^^
unknown variant `urgent`, expected one of `low`, `normal`, `high`

"#]]);
    bad(&entry("a", "depends_on = [true]")).stderr_eq(str![[r#"
error: stdin is not a batch of Tasks: TOML parse error at line 7, column 14
  |
7 | depends_on = [true]
  |              ^^^^^^
expected the key of a Task in this batch, or the id of one that is there already

"#]]);
    bad(&entry(
        "a",
        "description = \"x\"\ndescription_file = \"x.md\"",
    ))
    .stderr_eq(str![[r#"
error: Task `a`: it has both `description` and `description_file`

"#]]);
    for batch in [
        "",
        "{\"task\": []}",
        "title = \"Look\"",
        "[[tasks]]\nkey = \"a\"",
        "[[task]]\nproject = \"web\"\nkind = \"report\"\ntitle = \"Look\"\nticket = \"ENG-1\"",
        &entry("a", "repo = \"brig\""),
        &entry("a", "follow_up = \"b\""),
        &entry("a", "min_risk = \"none\""),
        &entry("a", "key = \"b\""),
    ] {
        bad(batch);
    }
    fs::write(home.path().join("plan.toml"), b"\xff").unwrap();
    home.brig(["task", "add", "--file", "plan.toml"])
        .current_dir(home.path())
        .assert()
        .code(2)
        .stdout_eq("");
}

#[test]
fn a_file_that_is_not_there_is_no_bad_usage() {
    let home = new_home().unwrap();
    home.brig(["task", "add", "--file", "nowhere.toml"])
        .assert()
        .code(1)
        .stdout_eq("")
        .stderr_eq(str![[r#"
error: could not read nowhere.toml: No such file or directory (os error 2)

"#]]);
}

#[test]
fn a_file_goes_with_no_flag_that_describes_one_task() {
    let home = new_home().unwrap();
    for flags in [
        &["--project", "web"][..],
        &["--kind", "report"],
        &["--repo", "brig"],
        &["--title", "Look"],
        &["--description", "Why?"],
        &["--description-file", "why.md"],
        &["--ticket", "ENG-1"],
        &["--part-of"],
        &["--min-risk", "low"],
        &["--priority", "low"],
        &["--depends-on", "1"],
        &["--follow-up", "1"],
    ] {
        home.brig(["task", "add", "--file", "-"])
            .args(flags)
            .stdin(entry("a", ""))
            .assert()
            .code(2)
            .stdout_eq("");
    }
}
