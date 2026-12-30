use anyhow::Result;
use brig_testkit::{BrigHome, RunningCoordinator, build_scenario, fixture_checkout};
use snapbox::cmd::OutputAssert;
use snapbox::str;

use crate::new_home;

fn home_with_repositories() -> Result<(BrigHome, RunningCoordinator)> {
    let home = new_home()?;
    let coordinator = home.start_coordinator()?;
    home.brig(["project", "add", "web"]).assert().code(0);
    for (name, origin) in [
        ("brig", "https://github.com/p-jackson/brig.git"),
        ("site", "https://github.com/p-jackson/site.git"),
        ("elsewhere", "https://git.example.com/ada/site.git"),
    ] {
        let checkout = home.path().join(name);
        fixture_checkout(&checkout, origin)?;
        let added = home.brig(["repo", "add", name]).arg(checkout).assert();
        added.code(0);
    }
    Ok((home, coordinator))
}

fn add(home: &BrigHome, kind: &str, more: &[&str]) -> OutputAssert {
    home.brig(["task", "add", "--project", "web", "--kind", kind])
        .args(["--title", "Look", "--description", "Why?"])
        .args(more)
        .assert()
}

fn add_batch(home: &BrigHome, more: &[&str], entries: &[(&str, &str, &str)]) -> OutputAssert {
    let entries = entries.iter().map(|(key, kind, rest)| {
        format!(
            "[[task]]\nkey = \"{key}\"\nproject = \"web\"\nkind = \"{kind}\"\n\
             title = \"Look\"\ndescription = \"Why?\"\n{rest}\n"
        )
    });
    home.brig(["task", "add", "--file", "-"])
        .args(more)
        .stdin(entries.collect::<String>())
        .assert()
}

#[test]
fn the_repository_a_task_names_is_shown() {
    let (home, _coordinator) = home_with_repositories().unwrap();
    add(&home, "pull-request", &["--repo", "brig"]).code(0);
    add(&home, "report", &["--repo", "elsewhere"]).code(0);
    add(&home, "report", &[]).code(0);
    let brig = |arguments: &[&str]| home.brig(arguments).assert().stderr_eq("").code(0);
    brig(&["task", "list"]).stdout_eq(str![[r#"
1  ready  web  brig       Look
2  ready  web  elsewhere  Look
3  ready  web  -          Look

"#]]);
    brig(&["task", "show", "1"]).stdout_eq(str![[r#"
Task 1: Look
State: ready
Project: web
Kind: pull-request
Repository: brig
Priority: normal

Why?

"#]]);
    brig(&["task", "show", "1", "--json"]).stdout_eq(str![[r#"
{
  "id": 1,
  "project": "web",
  "kind": "pull-request",
  "repository": "brig",
  "title": "Look",
...
"#]]);
    brig(&["task", "list", "--json"]).stdout_eq(str![[r#"
{
  "tasks": [
    {
      "id": 1,
      "project": "web",
      "kind": "pull-request",
      "repository": "brig",
...
      "id": 2,
      "project": "web",
      "kind": "report",
      "repository": "elsewhere",
...
      "id": 3,
      "project": "web",
      "kind": "report",
      "title": "Look",
...
"#]]);
}

#[test]
fn a_repository_that_a_task_cannot_name_is_refused() {
    let (home, _coordinator) = home_with_repositories().unwrap();
    add(&home, "pull-request", &["--repo", "elsewhere"])
        .code(1)
        .stdout_eq("")
        .stderr_eq(str![[r#"
error: the Coordinator refused: the `origin` of the Repository `elsewhere` is not on github.com, so it takes report Tasks only

"#]]);
    let refused = |kind, rest| {
        let good = ("good", "pull-request", "repo = \"brig\"");
        add_batch(&home, &[], &[good, ("bad", kind, rest)])
            .code(1)
            .stdout_eq("")
    };
    refused("pull-request", "repo = \"elsewhere\"").stderr_eq(str![[r#"
error: the Coordinator refused: Task `bad`: the `origin` of the Repository `elsewhere` is not on github.com, so it takes report Tasks only

"#]]);
    refused("report", "repo = \"nowhere\"").stderr_eq(str![[r#"
error: the Coordinator refused: Task `bad`: there is no Repository named `nowhere`

"#]]);
    refused("pull-request", "").stderr_eq(str![[r#"
error: the Coordinator refused: Task `bad`: `repository` is missing: a pull-request Task names the one it is worked in

"#]]);
    home.brig(["task", "list"]).assert().code(0).stdout_eq("");
}

#[test]
fn an_unclaimed_task_can_be_moved_to_another_repository() {
    let (home, _coordinator) = home_with_repositories().unwrap();
    add(&home, "pull-request", &["--repo", "brig"]).code(0);
    add(&home, "report", &["--repo", "brig"]).code(0);
    let edit = |id: &str, more: &[&str]| home.brig(["task", "edit", id]).args(more).assert();
    edit("1", &["--repo", "site"]).code(0).stdout_eq("");
    edit("1", &["--repo", "site"]).code(0);
    edit("2", &["--repo", "elsewhere"]).code(0);
    edit("2", &["--no-repo"]).code(0);
    for (more, expected) in [
        (
            &["--repo", "elsewhere"][..],
            "the `origin` of the Repository `elsewhere` is not on github.com, so it takes report \
             Tasks only",
        ),
        (
            &["--repo", "nowhere"],
            "there is no Repository named `nowhere`",
        ),
        (
            &["--no-repo"],
            "`repository` is missing: a pull-request Task names the one it is worked in",
        ),
    ] {
        edit("1", more)
            .code(1)
            .stdout_eq("")
            .stderr_eq(format!("error: the Coordinator refused: {expected}\n"));
    }
    let brig = |arguments: &[&str]| home.brig(arguments).assert().stderr_eq("").code(0);
    brig(&["task", "list"]).stdout_eq(str![[r#"
1  ready  web  site  Look
2  ready  web  -     Look

"#]]);
    brig(&["task", "history", "1"]).stdout_eq(str![[r#"
[..]  socket  added Task 1 to Project web: Look
[..]  socket  edited Task 1
  Repository before: brig
  Repository after: site

"#]]);
    brig(&["task", "history", "2"]).stdout_eq(str![[r#"
[..]  socket  added Task 2 to Project web: Look
[..]  socket  edited Task 2
  Repository before: brig
  Repository after: elsewhere
[..]  socket  edited Task 2
  Repository before: elsewhere
  Repository after: none

"#]]);
}

#[test]
fn dependencies_that_are_not_in_one_line_are_warned_about_after_the_ids() {
    let (home, _coordinator) = home_with_repositories().unwrap();
    let brig = "repo = \"brig\"";
    let batch = [
        ("first", "pull-request", brig),
        ("beside", "pull-request", brig),
        ("other", "pull-request", "repo = \"site\""),
        (
            "top",
            "pull-request",
            "repo = \"brig\"\ndepends_on = [\"middle\"]",
        ),
        ("middle", "report", "depends_on = [\"first\"]"),
        (
            "in-line",
            "report",
            "depends_on = [\"first\", \"top\", \"other\"]",
        ),
        (
            "not-in-line",
            "report",
            "depends_on = [\"first\", \"top\", \"beside\"]",
        ),
    ];
    let warning = str![[r#"
warning: Task 7 depends on the pull-request Tasks 1, 2, 4 of the Repository brig, which are not in one line: its Worker cannot start while two of them are unmerged

"#]];
    add_batch(&home, &[], &batch)
        .code(0)
        .stdout_eq(str![[r#"
first        1
beside       2
other        3
top          4
middle       5
in-line      6
not-in-line  7

"#]])
        .stderr_eq(warning);
    add(
        &home,
        "report",
        &["--depends-on", "2", "--depends-on", "4", "--json"],
    )
    .code(0)
    .stdout_eq(str![[r#"
{
  "tasks": [
    {
      "id": 8
    }
  ]
}

"#]])
    .stderr_eq(str![[r#"
warning: Task 8 depends on the pull-request Tasks 2, 4 of the Repository brig, which are not in one line: its Worker cannot start while two of them are unmerged

"#]]);
    add(&home, "report", &["--depends-on", "1", "--depends-on", "4"])
        .code(0)
        .stdout_eq("9\n")
        .stderr_eq("");
}

#[test]
fn a_claimed_pull_request_task_shows_the_plan_stage() {
    let home = new_home().unwrap();
    build_scenario("held-pull-request-task", home.paths()).unwrap();
    let _coordinator = home.start_coordinator().unwrap();
    home.brig(["task", "list"])
        .assert()
        .code(0)
        .stdout_eq("1  claimed by brig-1, plan  web  brig  Cache the answers\n");
    home.brig(["task", "show", "1"])
        .assert()
        .code(0)
        .stdout_eq(str![[r#"
Task 1: Cache the answers
State: claimed
Worker: brig-1
Stage: plan
...
"#]]);
}
