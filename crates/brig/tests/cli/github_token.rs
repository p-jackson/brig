use anyhow::Result;
use brig_testkit::{
    Answer, BrigHome, RunningCoordinator, SbxStandIn, fixture_checkout,
    live_workers_of_a_repository,
};
use snapbox::cmd::OutputAssert;
use snapbox::str;

use crate::new_home;
use crate::worker::{failing, saying, words};

const BOTH: &str = "brig-brig-1\nbrig-brig-2\n";
const NONE_STORED: &str = "ERROR: no secret found for service \"github\" in scope \"brig-brig-1\"";

fn home_with_two_workers() -> Result<(BrigHome, RunningCoordinator)> {
    let home = new_home()?;
    live_workers_of_a_repository(home.paths(), &["brig-1", "brig-2"])?;
    let coordinator = home.start_coordinator()?;
    Ok((home, coordinator))
}

fn repo(home: &BrigHome, stand_in: &SbxStandIn, arguments: &[&str]) -> OutputAssert {
    home.brig(["repo"])
        .args(arguments)
        .envs(stand_in.environment())
        .env("SSH_AUTH_SOCK", "/agent")
        .assert()
}

fn expect(stand_in: &SbxStandIn, sandbox: &str, removed: &Answer) -> Result<()> {
    stand_in.expect(["ls", "--quiet"], &saying(BOTH))?;
    let remove = ["secret", "rm", "github", "--force", "--sandbox", sandbox];
    stand_in.expect(remove, removed)
}

fn expect_stored(stand_in: &SbxStandIn, sandbox: &str, stored: &Answer) -> Result<()> {
    let store = ["secret", "set", "github", "--sandbox", sandbox];
    stand_in.expect(store, stored)
}

fn secret_calls(stand_in: &SbxStandIn) -> Result<Vec<String>> {
    let calls = stand_in.calls()?;
    let made = calls.iter().map(|call| words(call).join(" "));
    Ok(made.filter(|call| call != "ls --quiet").collect())
}

#[test]
fn a_changed_token_command_and_a_refresh_reach_every_worker_of_the_repository() {
    let (home, _coordinator) = home_with_two_workers().unwrap();
    let edit = ["edit", "brig", "--github-token-command", "echo 'a b'"];
    let done = Answer::default();
    let expected: Vec<_> = ["brig-brig-1", "brig-brig-2"]
        .into_iter()
        .flat_map(|sandbox| {
            [
                format!("secret rm github --force --sandbox {sandbox}"),
                format!("secret set github --sandbox {sandbox} --no-input --command echo 'a b'"),
            ]
        })
        .collect();
    for (arguments, removed) in [
        (&edit[..], &failing(NONE_STORED)),
        (&edit[..], &done),
        (&["refresh-token", "brig"], &done),
    ] {
        let stand_in = SbxStandIn::new().unwrap();
        for sandbox in ["brig-brig-1", "brig-brig-2"] {
            expect(&stand_in, sandbox, removed).unwrap();
            expect_stored(&stand_in, sandbox, &done).unwrap();
        }
        repo(&home, &stand_in, arguments)
            .code(0)
            .stdout_eq(str![[r#"
Stored the GitHub token of brig-1 again
Stored the GitHub token of brig-2 again

"#]])
            .stderr_eq("");
        assert_eq!(secret_calls(&stand_in).unwrap(), expected);
    }

    let stand_in = SbxStandIn::new().unwrap();
    repo(&home, &stand_in, &["edit", "brig", "--kit", "one"])
        .code(0)
        .stdout_eq("");
    assert!(stand_in.calls().unwrap().is_empty());
}

#[test]
fn a_token_command_taken_away_takes_the_token_from_every_worker() {
    let (home, _coordinator) = home_with_two_workers().unwrap();
    let stand_in = SbxStandIn::new().unwrap();
    for sandbox in ["brig-brig-1", "brig-brig-2"] {
        expect(&stand_in, sandbox, &Answer::default()).unwrap();
        expect_stored(&stand_in, sandbox, &Answer::default()).unwrap();
    }
    let edit = ["edit", "brig", "--github-token-command", "echo a"];
    repo(&home, &stand_in, &edit).code(0);

    let stand_in = SbxStandIn::new().unwrap();
    for sandbox in ["brig-brig-1", "brig-brig-2"] {
        expect(&stand_in, sandbox, &Answer::default()).unwrap();
    }
    repo(
        &home,
        &stand_in,
        &["edit", "brig", "--no-github-token-command"],
    )
    .code(0)
    .stdout_eq("brig-1 has no GitHub token of its own any more\nbrig-2 has no GitHub token of its own any more\n")
    .stderr_eq("");
    assert_eq!(secret_calls(&stand_in).unwrap().len(), 2);
}

#[test]
fn a_token_command_that_does_not_work_takes_no_token_away() {
    let (home, _coordinator) = home_with_two_workers().unwrap();
    let stand_in = SbxStandIn::new().unwrap();
    for _ in 0..4 {
        stand_in.expect(["ls", "--quiet"], &saying(BOTH)).unwrap();
    }
    let command = "echo hunter2; echo hunter2 >&2; exit 3";
    let edit = ["edit", "brig", "--github-token-command", command];
    repo(&home, &stand_in, &edit)
        .code(1)
        .stdout_eq("")
        .stderr_eq(str![[r#"
error: the Repository brig is edited, but its Workers still need `brig repo refresh-token brig`: every Worker keeps the GitHub token it has: the GitHub token command failed or printed nothing (exit status: 3): run it yourself to see why

"#]]);
    repo(&home, &stand_in, &["refresh-token", "brig"])
        .code(1)
        .stdout_eq("")
        .stderr_eq(str![[r#"
error: every Worker keeps the GitHub token it has: the GitHub token command failed or printed nothing (exit status: 3): run it yourself to see why

"#]]);
    assert_eq!(stand_in.calls().unwrap().len(), 4);
}

#[test]
fn a_worker_whose_token_is_not_removed_is_named_and_the_others_are_served() {
    let (home, _coordinator) = home_with_two_workers().unwrap();
    let stand_in = SbxStandIn::new().unwrap();
    expect(&stand_in, "brig-brig-1", &failing("no daemon")).unwrap();
    expect(&stand_in, "brig-brig-2", &Answer::default()).unwrap();
    expect_stored(&stand_in, "brig-brig-2", &Answer::default()).unwrap();
    let edit = ["edit", "brig", "--github-token-command", "echo a"];
    repo(&home, &stand_in, &edit)
        .code(1)
        .stdout_eq("Stored the GitHub token of brig-2 again\n")
        .stderr_eq(str![[r#"
warning: the old GitHub token of brig-1 could not be removed: `sbx secret` ended with exit status: 1: no daemon
error: the Repository brig is edited, but its Workers still need `brig repo refresh-token brig`: the GitHub token was not refreshed for brig-1

"#]]);

    let stand_in = SbxStandIn::new().unwrap();
    expect(&stand_in, "brig-brig-1", &Answer::default()).unwrap();
    expect_stored(&stand_in, "brig-brig-1", &Answer::default()).unwrap();
    stand_in.expect(["ls"], &saying("brig-brig-1\n")).unwrap();
    repo(&home, &stand_in, &["refresh-token", "brig"])
        .code(0)
        .stdout_eq("Stored the GitHub token of brig-1 again\n")
        .stderr_eq(str![[r#"
warning: the Worker brig-2 has no Sandbox to give a GitHub token to: if it is still being made, run `brig repo refresh-token brig` once it is

"#]]);
}

#[test]
fn a_token_that_is_not_stored_leaves_the_other_workers_theirs() {
    let (home, _coordinator) = home_with_two_workers().unwrap();
    let stand_in = SbxStandIn::new().unwrap();
    expect(&stand_in, "brig-brig-1", &Answer::default()).unwrap();
    expect_stored(&stand_in, "brig-brig-1", &failing("exit 1")).unwrap();
    stand_in.expect(["ls", "--quiet"], &saying(BOTH)).unwrap();
    let edit = ["edit", "brig", "--github-token-command", "echo a"];
    repo(&home, &stand_in, &edit)
        .code(1)
        .stdout_eq("")
        .stderr_eq(str![[r#"
warning: brig-1 has no GitHub token of its own now, because storing it failed: `sbx secret` ended with exit status: 1: exit 1
error: the Repository brig is edited, but its Workers still need `brig repo refresh-token brig`: the GitHub token was not refreshed for brig-1, brig-2

"#]]);
    assert_eq!(secret_calls(&stand_in).unwrap().len(), 2);
}

#[test]
fn only_the_workers_of_a_registered_repository_are_refreshed() {
    let (home, _coordinator) = home_with_two_workers().unwrap();
    let site = home.path().join("site");
    fixture_checkout(&site, "https://github.com/ada/site.git").unwrap();
    let stand_in = SbxStandIn::new().unwrap();
    repo(&home, &stand_in, &["add", "site", site.to_str().unwrap()]).code(0);
    repo(&home, &stand_in, &["refresh-token", "site"])
        .code(0)
        .stdout_eq("The Repository site has no Workers\n")
        .stderr_eq("");
    repo(&home, &stand_in, &["refresh-token", "web"])
        .code(1)
        .stderr_eq("error: there is no Repository named `web`\n");
    assert!(stand_in.calls().unwrap().is_empty());
}
