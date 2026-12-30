use std::fs;

use anyhow::Result;
use brig_testkit::{BrigHome, RunningCoordinator, build_scenario, fixture_checkout, git};
use snapbox::cmd::OutputAssert;
use snapbox::str;

use crate::new_home;

const ON_GITHUB: &str = "git@github.com:p-jackson/brig.git";
const ELSEWHERE: &str = "https://git.example.com/ada/site.git";

fn repo(home: &BrigHome, arguments: &[&str]) -> OutputAssert {
    home.brig(["repo"])
        .args(arguments)
        .current_dir(home.path())
        .assert()
}

fn done(home: &BrigHome, arguments: &[&str]) {
    repo(home, arguments).code(0).stdout_eq("").stderr_eq("");
}

fn refused(home: &BrigHome, arguments: &[&str]) -> OutputAssert {
    repo(home, arguments).code(1).stdout_eq("")
}

fn list(home: &BrigHome) -> OutputAssert {
    repo(home, &["list"]).code(0).stderr_eq("")
}

fn history(home: &BrigHome) -> OutputAssert {
    home.brig(["coordinator", "history"]).assert().code(0)
}

fn home_with_brig() -> Result<(BrigHome, RunningCoordinator)> {
    let home = new_home()?;
    let coordinator = home.start_coordinator()?;
    fixture_checkout(&home.path().join("brig"), ON_GITHUB)?;
    fs::write(home.path().join("setup"), "")?;
    let given = ["--kit", "one", "--setup", "setup"];
    let command = ["--github-token-command", "pass show a"];
    done(
        &home,
        &[&["add", "brig", "brig"][..], &given, &command].concat(),
    );
    Ok((home, coordinator))
}

fn add_task(home: &BrigHome, kind: &str, repository: &str) {
    home.brig(["task", "add", "--project", "web", "--kind", kind])
        .args(["--title", "Look", "--description", "Why?"])
        .args(["--repo", repository])
        .assert()
        .code(0);
}

#[test]
fn an_edit_changes_only_what_is_given_and_is_recorded() {
    let (home, _coordinator) = home_with_brig().unwrap();
    fixture_checkout(&home.path().join("moved"), ELSEWHERE).unwrap();
    let edit = |more: &[&str]| done(&home, &[&["edit", "brig"], more].concat());
    edit(&["--kit", "two", "--kit", "./three"]);
    list(&home).stdout_eq(str![[r#"
brig
  Path: [HOME]/brig
  On github.com: p-jackson/brig
  Kit: two
  Kit: [HOME]/three
  Setup script: [HOME]/setup
  GitHub token command: pass show a

"#]]);
    edit(&["--path", "moved", "--github-token-command", "pass show b"]);
    edit(&["--kit", "two", "--kit", "./three"]);
    edit(&["--no-kits", "--no-setup", "--no-github-token-command"]);
    list(&home).stdout_eq(str![[r#"
brig
  Path: [HOME]/moved
  On github.com: no

"#]]);
    edit(&["--setup", "setup"]);
    history(&home).stdout_eq(str![[r#"
[..]  socket  registered Repository brig at [HOME]/brig
[..]  socket  edited Repository brig
  Kits before: one
  Kits after: two, [HOME]/three
[..]  socket  edited Repository brig
  Path before: [HOME]/brig
  Path after: [HOME]/moved
  On github.com before: p-jackson/brig
  On github.com after: no
  GitHub token command before: pass show a
  GitHub token command after: pass show b
[..]  socket  edited Repository brig
  Kits before: two, [HOME]/three
  Kits after: none
  Setup script before: [HOME]/setup
  Setup script after: none
  GitHub token command before: pass show b
  GitHub token command after: none
[..]  socket  edited Repository brig
  Setup script before: none
  Setup script after: [HOME]/setup

"#]]);
}

#[test]
fn the_same_path_again_reads_origin_again() {
    let (home, _coordinator) = home_with_brig().unwrap();
    let checkout = home.path().join("brig");
    let renamed = "https://github.com/ada/brig";
    git(&checkout, ["remote", "set-url", "origin", renamed]).unwrap();
    repo(&home, &["check", "brig"]).code(1);
    done(&home, &["edit", "brig", "--path", "brig"]);
    repo(&home, &["check", "brig"]).code(0);
    home.brig(["coordinator", "history", "--json"])
        .assert()
        .code(0)
        .stdout_eq(str![[r#"
...
      "kind": "repository_edited",
      "name": "brig",
      "github": {
        "before": "p-jackson/brig",
        "after": "ada/brig"
      }
    }
  ]
}

"#]]);
}

#[test]
fn a_refused_edit_changes_nothing() {
    let (home, _coordinator) = home_with_brig().unwrap();
    for name in ["site", "dirty"] {
        fixture_checkout(&home.path().join(name), ON_GITHUB).unwrap();
    }
    fs::write(home.path().join("dirty/.env"), "").unwrap();
    done(&home, &["add", "site", "site"]);
    let before = history(&home).get_output().stdout.clone();
    let edit = |name, more: &[&str]| refused(&home, &[&["edit", name], more].concat());
    edit("brig", &["--path", "dirty", "--no-kits"]).stderr_eq(str![[r#"
error: the Coordinator refused: the checkout is not clean: ignored: .env

"#]]);
    for script in ["brig/README.md", "site/README.md"] {
        edit("brig", &["--setup", script, "--no-kits"]).stderr_eq(str![[r#"
error: the Coordinator refused: the setup script [HOME]/[..]/README.md is inside the checkout [HOME]/[..]: keep it outside

"#]]);
    }
    edit("brig", &["--setup", "nowhere"]).stderr_eq(str![[r#"
error: the Coordinator refused: could not find the setup script [HOME]/nowhere: No such file or directory (os error 2)

"#]]);
    edit("nowhere", &["--no-kits"]).stderr_eq(str![[r#"
error: the Coordinator refused: there is no Repository named `nowhere`

"#]]);
    fs::create_dir(home.path().join("scripts")).unwrap();
    fs::write(home.path().join("scripts/setup"), "").unwrap();
    done(&home, &["edit", "brig", "--setup", "scripts/setup"]);
    fs::remove_dir_all(home.path().join("scripts")).unwrap();
    fixture_checkout(&home.path().join("scripts"), ON_GITHUB).unwrap();
    for name in ["brig", "site"] {
        edit(name, &["--path", "scripts"]).stderr_eq(str![[r#"
error: the Coordinator refused: the setup script [HOME]/scripts/setup of the Repository `brig` is inside the checkout

"#]]);
    }
    let after = history(&home).get_output().stdout.clone();
    let after = String::from_utf8(after).unwrap();
    let edited = after.strip_prefix(&*String::from_utf8(before).unwrap());
    assert_eq!(edited.unwrap().matches("socket").count(), 1);
}

#[test]
fn a_path_with_no_github_origin_is_refused_while_a_pull_request_task_needs_one() {
    let (home, _coordinator) = home_with_brig().unwrap();
    fixture_checkout(&home.path().join("moved"), ELSEWHERE).unwrap();
    home.brig(["project", "add", "web"]).assert().code(0);
    add_task(&home, "report", "brig");
    add_task(&home, "pull-request", "brig");
    let edit = ["edit", "brig", "--path", "moved"];
    refused(&home, &edit).stderr_eq(str![[r#"
error: the Coordinator refused: the `origin` of the checkout is not on github.com, and the Repository `brig` is named by pull-request Task 2

"#]]);
    home.brig(["task", "cancel", "2"]).assert().code(0);
    done(&home, &edit);
}

#[test]
fn a_removed_repository_is_gone_and_its_tasks_still_name_it() {
    let (home, _coordinator) = home_with_brig().unwrap();
    home.brig(["project", "add", "web"]).assert().code(0);
    for _ in 0..12 {
        add_task(&home, "report", "brig");
    }
    refused(&home, &["remove", "brig"]).stderr_eq(str![[r#"
error: the Coordinator refused: the Repository `brig` is still used by unfinished Tasks 1, 2, 3, 4, 5, 6, 7, 8, 9, 10 and 2 more

"#]]);
    for id in 1..=12 {
        let id = id.to_string();
        home.brig(["task", "cancel", &id]).assert().code(0);
    }
    done(&home, &["remove", "brig"]);
    list(&home).stdout_eq("");
    for arguments in [
        &["remove", "brig"][..],
        &["check", "brig"],
        &["edit", "brig", "--no-kits"],
    ] {
        refused(&home, arguments).stderr_eq(str![[r#"
error: the Coordinator refused: there is no Repository named `brig`

"#]]);
    }
    home.brig(["task", "show", "1"])
        .assert()
        .code(0)
        .stdout_eq(str![[r#"
Task 1: Look
State: cancelled
Project: web
Kind: report
Repository: brig
...
"#]]);
    done(&home, &["add", "brig", "brig", "--setup", "setup"]);
    list(&home).stdout_eq(str![[r#"
brig
  Path: [HOME]/brig
  On github.com: p-jackson/brig
  Setup script: [HOME]/setup

"#]]);
    history(&home).stdout_eq(str![[r#"
...
[..]  socket  removed Repository brig
[..]  socket  registered Repository brig at [HOME]/brig

"#]]);
}

#[test]
fn what_a_worker_uses_is_neither_moved_nor_removed() {
    let home = new_home().unwrap();
    build_scenario("held-pull-request-task", home.paths()).unwrap();
    let _coordinator = home.start_coordinator().unwrap();
    fixture_checkout(&home.path().join("moved"), ON_GITHUB).unwrap();
    let edit = ["edit", "brig", "--path", "moved"];
    refused(&home, &edit).stderr_eq(str![[r#"
error: the Coordinator refused: the path of the Repository `brig` cannot be edited while a Worker holds Task 1

"#]]);
    done(&home, &["edit", "brig", "--kit", "one"]);
    refused(&home, &["remove", "brig"]).stderr_eq(str![[r#"
error: the Coordinator refused: the Repository `brig` is still used by Worker brig-1 and unfinished Task 1

"#]]);
    home.brig(["task", "release", "1"]).assert().code(0);
    done(&home, &edit);
    home.brig(["task", "cancel", "1"]).assert().code(0);
    refused(&home, &["remove", "brig"]).stderr_eq(str![[r#"
error: the Coordinator refused: the Repository `brig` is still used by Worker brig-1

"#]]);
}
