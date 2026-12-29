use std::fs;
use std::os::unix::fs::symlink;

use brig_testkit::{BrigHome, fixture_checkout, git};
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

fn list(home: &BrigHome) -> OutputAssert {
    repo(home, &["list"]).code(0).stderr_eq("")
}

#[test]
fn repositories_are_registered_and_listed_with_all_they_were_given() {
    let home = new_home().unwrap();
    let _coordinator = home.start_coordinator().unwrap();
    list(&home).stdout_eq("");
    fixture_checkout(&home.path().join("site"), ELSEWHERE).unwrap();
    fixture_checkout(&home.path().join("brig"), ON_GITHUB).unwrap();
    fs::write(home.path().join("setup"), "").unwrap();
    repo(&home, &["add", "site", "site"])
        .code(0)
        .stdout_eq("")
        .stderr_eq("");
    let leaves_a_mark = format!("touch {}", home.path().join("ran").display());
    repo(
        &home,
        &[
            "add",
            "brig",
            "./brig/",
            "--kit",
            "ghcr.io/ada/no-such-kit:1",
            "--kit",
            "./kits/mine",
            "--setup",
            "setup",
            "--github-token-command",
            &leaves_a_mark,
        ],
    )
    .code(0)
    .stdout_eq("")
    .stderr_eq("");
    list(&home).stdout_eq(str![[r#"
brig
  Path: [HOME]/brig
  On github.com: p-jackson/brig
  Kit: ghcr.io/ada/no-such-kit:1
  Kit: [HOME]/kits/mine
  Setup script: [HOME]/setup
  GitHub token command: touch [HOME]/ran
site
  Path: [HOME]/site
  On github.com: no

"#]]);
    repo(&home, &["list", "--json"])
        .code(0)
        .stdout_eq(str![[r#"
{
  "repositories": [
    {
      "name": "brig",
      "path": "[HOME]/brig",
      "kits": [
        "ghcr.io/ada/no-such-kit:1",
        "[HOME]/kits/mine"
      ],
      "setup_script": "[HOME]/setup",
      "github_token_command": "touch [HOME]/ran",
      "github": {
        "owner": "p-jackson",
        "name": "brig"
      }
    },
    {
      "name": "site",
      "path": "[HOME]/site",
      "kits": []
    }
  ]
}

"#]])
        .stderr_eq("");
    assert!(!home.path().join("ran").exists());
    home.brig(["coordinator", "history"])
        .assert()
        .code(0)
        .stdout_eq(str![[r#"
[..]  socket  registered Repository site at [HOME]/site
[..]  socket  registered Repository brig at [HOME]/brig

"#]]);
}

#[test]
fn a_refused_checkout_is_not_registered() {
    let home = new_home().unwrap();
    let _coordinator = home.start_coordinator().unwrap();
    let main = home.path().join("main");
    fixture_checkout(&main, ON_GITHUB).unwrap();
    fs::create_dir(home.path().join("plain")).unwrap();
    git(&main, ["worktree", "add", "--quiet", "../second"]).unwrap();
    let refused = |name: &str, path: &str| repo(&home, &["add", name, path]).code(1).stdout_eq("");
    refused("brig", "second").stderr_eq(str![[r#"
error: the Coordinator refused: the checkout is a secondary worktree of [HOME]/main/.git: use the main one

"#]]);
    refused("brig", "nowhere").stderr_eq(str![[r#"
error: the Coordinator refused: could not find the checkout [HOME]/nowhere: No such file or directory (os error 2)

"#]]);
    refused("brig", "plain").stderr_eq(str![[r#"
error: the Coordinator refused: the directory is not a git checkout: fatal: not a git repository[..]

"#]]);
    refused("Brig", "main").stderr_eq(str![[r#"
error: the Coordinator refused: `name` is not a name: a name is 1 to 48 bytes of lower-case letters, digits and `-`, starting with a letter

"#]]);
    fs::write(main.join(".env"), "").unwrap();
    refused("brig", "main").stderr_eq(str![[r#"
error: the Coordinator refused: the checkout is not clean: ignored: .env

"#]]);
    fs::remove_file(main.join(".env")).unwrap();
    list(&home).stdout_eq("");
    home.brig(["coordinator", "history"])
        .assert()
        .code(0)
        .stdout_eq("");
    repo(&home, &["add", "brig", "main"]).code(0);
    refused("brig", "main").stderr_eq(str![[r#"
error: the Coordinator refused: there is already a Repository named `brig`

"#]]);
}

#[test]
fn check_says_what_is_wrong_with_the_checkout_now() {
    let home = new_home().unwrap();
    let _coordinator = home.start_coordinator().unwrap();
    let checkout = home.path().join("brig");
    fixture_checkout(&checkout, ON_GITHUB).unwrap();
    repo(&home, &["add", "brig", "brig"]).code(0);
    let passes = || {
        repo(&home, &["check", "brig"])
            .code(0)
            .stdout_eq("The checkout of brig is clean\n")
            .stderr_eq("");
    };
    let fails = || repo(&home, &["check", "brig"]).code(1).stdout_eq("");
    passes();

    fs::write(checkout.join("README.md"), "Changed\n").unwrap();
    fs::write(checkout.join("notes"), "").unwrap();
    fs::create_dir(checkout.join("target")).unwrap();
    fs::write(checkout.join("target/built"), "").unwrap();
    fails().stderr_eq(str![[r#"
error: the Coordinator refused: the checkout is not clean: modified: README.md; untracked: notes; ignored: target/

"#]]);
    git(&checkout, ["checkout", "--quiet", "."]).unwrap();
    git(&checkout, ["clean", "--quiet", "-fdx"]).unwrap();
    passes();

    let https = "https://github.com/p-jackson/brig";
    git(&checkout, ["remote", "set-url", "origin", https]).unwrap();
    passes();
    git(&checkout, ["remote", "set-url", "origin", ELSEWHERE]).unwrap();
    fails().stderr_eq(str![[r#"
error: the Coordinator refused: `origin` is now not on github.com, and at registration it was p-jackson/brig on github.com

"#]]);
    git(&checkout, ["remote", "set-url", "origin", ON_GITHUB]).unwrap();
    fs::rename(&checkout, home.path().join("elsewhere")).unwrap();
    symlink("elsewhere", &checkout).unwrap();
    fails().stderr_eq(str![[r#"
error: the Coordinator refused: the checkout has moved: [HOME]/brig now leads to [HOME]/elsewhere

"#]]);
    fixture_checkout(&home.path().join("site"), ON_GITHUB).unwrap();
    let script = "elsewhere/README.md";
    repo(&home, &["add", "site", "site", "--setup", script])
        .code(1)
        .stderr_eq(str![[r#"
error: the Coordinator refused: the setup script [HOME]/elsewhere/README.md is inside the checkout [HOME]/brig: keep it outside

"#]]);
    repo(&home, &["check", "site"])
        .code(1)
        .stdout_eq("")
        .stderr_eq(str![[r#"
error: the Coordinator refused: there is no Repository named `site`

"#]]);
}

#[test]
fn a_setup_script_inside_any_checkout_is_refused() {
    let home = new_home().unwrap();
    let _coordinator = home.start_coordinator().unwrap();
    for name in ["brig", "site"] {
        fixture_checkout(&home.path().join(name), ON_GITHUB).unwrap();
    }
    let add = |name: &str, script: &str| repo(&home, &["add", name, name, "--setup", script]);
    add("brig", "brig/README.md").code(1).stderr_eq(str![[r#"
error: the Coordinator refused: the setup script [HOME]/brig/README.md is inside the checkout [HOME]/brig: keep it outside

"#]]);
    symlink("site/README.md", home.path().join("link")).unwrap();
    add("brig", "link").code(0);
    repo(&home, &["add", "site", "site"])
        .code(1)
        .stderr_eq(str![[r#"
error: the Coordinator refused: the setup script [HOME]/link of the Repository `brig` is inside the checkout

"#]]);
    fs::remove_file(home.path().join("link")).unwrap();
    symlink("brig/README.md", home.path().join("link")).unwrap();
    for script in ["link", "site/../brig/README.md"] {
        add("site", script).code(1).stderr_eq(str![[r#"
error: the Coordinator refused: the setup script [HOME]/[..] is inside the checkout [HOME]/brig: keep it outside

"#]]);
    }
    add("site", "nowhere").code(1).stderr_eq(str![[r#"
error: the Coordinator refused: could not find the setup script [HOME]/nowhere: No such file or directory (os error 2)

"#]]);
    fs::write(home.path().join("brig-setup"), "").unwrap();
    add("site", "brig-setup").code(0);
}

#[test]
fn a_setup_script_may_not_be_reached_through_a_checkout() {
    let home = new_home().unwrap();
    let _coordinator = home.start_coordinator().unwrap();
    let site = home.path().join("site");
    fixture_checkout(&site, ON_GITHUB).unwrap();
    fs::create_dir(home.path().join("out")).unwrap();
    fs::write(home.path().join("out/setup"), "").unwrap();
    symlink("../out", site.join("tools")).unwrap();
    git(&site, ["add", "."]).unwrap();
    git(&site, ["commit", "--quiet", "--message", "Link"]).unwrap();
    symlink("site/tools", home.path().join("link")).unwrap();
    for script in ["site/tools/setup", "link/setup"] {
        repo(&home, &["add", "site", "site", "--setup", script])
            .code(1)
            .stderr_eq(str![[r#"
error: the Coordinator refused: the setup script [HOME]/[..]/setup is inside the checkout [HOME]/site: keep it outside

"#]]);
    }
    fixture_checkout(&home.path().join("brig"), ON_GITHUB).unwrap();
    repo(&home, &["add", "brig", "brig", "--setup", "out/setup"]).code(0);
    fs::remove_dir_all(home.path().join("out")).unwrap();
    fixture_checkout(&home.path().join("out"), ON_GITHUB).unwrap();
    repo(&home, &["add", "out", "out"])
        .code(1)
        .stderr_eq(str![[r#"
error: the Coordinator refused: the setup script [HOME]/out/setup of the Repository `brig` is inside the checkout

"#]]);
}

#[test]
fn no_task_can_name_a_repository_yet() {
    let home = new_home().unwrap();
    let _coordinator = home.start_coordinator().unwrap();
    fixture_checkout(&home.path().join("brig"), ON_GITHUB).unwrap();
    repo(&home, &["add", "brig", "brig"]).code(0);
    home.brig(["project", "add", "web"]).assert().code(0);
    home.brig(["task", "add", "--project", "web", "--kind", "report"])
        .args(["--title", "Look", "--ticket", "ENG-1", "--repo", "brig"])
        .assert()
        .code(1)
        .stdout_eq("")
        .stderr_eq(str![[r#"
error: the Coordinator refused: the Repository `brig` is registered, and no Task can name one yet

"#]]);
}
