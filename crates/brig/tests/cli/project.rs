use snapbox::str;

use crate::new_home;

#[test]
fn projects_are_created_renamed_and_listed_by_name() {
    let home = new_home().unwrap();
    let _coordinator = home.start_coordinator().unwrap();
    home.brig(["project", "list"])
        .assert()
        .code(0)
        .stdout_eq("")
        .stderr_eq("");
    for arguments in [
        &["project", "add", "web"][..],
        &["project", "add", "api"],
        &["project", "rename", "api", "zebra-2"],
    ] {
        home.brig(arguments)
            .assert()
            .code(0)
            .stdout_eq("")
            .stderr_eq("");
    }
    home.brig(["project", "list"])
        .assert()
        .code(0)
        .stdout_eq(str![[r#"
web
zebra-2

"#]])
        .stderr_eq("");
    home.brig(["project", "list", "--json"])
        .assert()
        .code(0)
        .stdout_eq(str![[r#"
{
  "projects": [
    {
      "name": "web"
    },
    {
      "name": "zebra-2"
    }
  ]
}

"#]])
        .stderr_eq("");
}

#[test]
fn a_refusal_says_why_and_exits_1() {
    let home = new_home().unwrap();
    let _coordinator = home.start_coordinator().unwrap();
    home.brig(["project", "add", "web"]).assert().code(0);
    home.brig(["project", "add", "web"])
        .assert()
        .code(1)
        .stdout_eq("")
        .stderr_eq(str![[r#"
error: the Coordinator refused: there is already a Project named `web`

"#]]);
    home.brig(["project", "add", "Web"])
        .assert()
        .code(1)
        .stdout_eq("")
        .stderr_eq(str![[r#"
error: the Coordinator refused: `name` is not a name: a name is 1 to 48 bytes of lower-case letters, digits and `-`, starting with a letter

"#]]);
    home.brig(["project", "rename", "api", "site"])
        .assert()
        .code(1)
        .stdout_eq("")
        .stderr_eq(str![[r#"
error: the Coordinator refused: there is no Project named `api`

"#]]);
}

#[test]
fn without_a_coordinator_every_command_says_how_to_start_one() {
    let home = new_home().unwrap();
    for arguments in [
        &["project", "add", "web"][..],
        &["project", "rename", "web", "site"],
        &["project", "list"],
        &["project", "list", "--json"],
        &["repo", "add", "brig", "."],
        &["repo", "check", "brig"],
        &["repo", "list"],
        &["coordinator", "history"],
        &["coordinator", "history", "--json"],
        &["task", "list"],
        &["task", "show", "1"],
        &["task", "history", "1"],
        &["refusal", "list"],
    ] {
        home.brig(arguments)
            .assert()
            .code(3)
            .stdout_eq("")
            .stderr_eq(str![[r#"
error: the Coordinator is not running: start it with `brig coordinator run`

"#]]);
    }
}
