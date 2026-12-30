use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::thread;

use anyhow::{Context, Result};
use brig_testkit::{BrigHome, live_workers_with_no_repository, one_live_worker};
use snapbox::str;

use crate::{add_report, brig_worker, new_home, run_as, start_with_a_project};

struct Agent {
    notes: PathBuf,
    memory: PathBuf,
    transcript: PathBuf,
}

impl Agent {
    fn leaves_files_in(home: &BrigHome) -> Result<Self> {
        let project = home.path().join("agent/.claude/projects/-workspace");
        let agent = Self {
            notes: home.path().join("agent/workspace/drafts/notes.md"),
            memory: project.join("memory/MEMORY.md"),
            transcript: project.join("1.jsonl"),
        };
        for file in [&agent.notes, &agent.memory, &agent.transcript] {
            fs::create_dir_all(file.parent().context("it is in a directory")?)?;
            fs::write(file, "of the Task before")?;
        }
        Ok(agent)
    }

    fn what_is_left(&self) -> [bool; 3] {
        [&self.notes, &self.memory, &self.transcript].map(|file| file.exists())
    }
}

#[test]
fn a_newly_claimed_task_starts_from_an_empty_working_directory_and_a_resumed_one_does_not() {
    let home = new_home().unwrap();
    let ada = &live_workers_with_no_repository(home.paths(), &["ada"]).unwrap()[0];
    let _coordinator = start_with_a_project(&home).unwrap();
    add_report(&home, "Look into caching", &[]);
    add_report(
        &home,
        "Compare the two",
        &[
            "--ticket",
            "owner/repo#12",
            "--part-of",
            "--min-risk",
            "high",
            "--priority",
            "high",
        ],
    );
    let agent = Agent::leaves_files_in(&home).unwrap();
    run_as(&home, ada, &["next"]).code(0).stdout_eq(str![[r#"
accepted
Newly claimed: the reset ran, and [HOME]/agent/workspace is empty
Task 2: Compare the two
Kind: report
Priority: high
Minimum Risk Level: high
Ticket: part of owner/repo#12
Stage: plan
Accepted next: plan

- What is there?

"#]]);
    assert_eq!(agent.what_is_left(), [false, false, true]);

    let agent = Agent::leaves_files_in(&home).unwrap();
    run_as(&home, ada, &["next"]).code(0).stdout_eq(str![[r#"
accepted
Resumed: this Worker held the Task already
Task 2: Compare the two
Kind: report
Priority: high
Minimum Risk Level: high
Ticket: part of owner/repo#12
Stage: plan
Accepted next: plan

- What is there?

"#]]);
    assert_eq!(agent.what_is_left(), [true, true, true]);
}

#[test]
fn a_reset_that_failed_leaves_the_worker_stuck_until_it_runs_again() {
    let home = new_home().unwrap();
    let ada = &live_workers_with_no_repository(home.paths(), &["ada"]).unwrap()[0];
    let _coordinator = start_with_a_project(&home).unwrap();
    add_report(&home, "Look into caching", &[]);
    let agent = Agent::leaves_files_in(&home).unwrap();
    let locked = &home.path().join("agent/.claude/projects");
    fs::set_permissions(locked, fs::Permissions::from_mode(0o000)).unwrap();
    let url = format!("http://127.0.0.1:{}", ada.port);
    for _ in 0..2 {
        brig_worker(&home, &url, &ada.token)
            .arg("next")
            .assert()
            .code(1)
            .stdout_eq("")
            .stderr_eq(str![[r#"
error: the reset failed, so Task 1 was not started and is marked stuck: could not list [HOME]/agent/.claude/projects: Permission denied (os error 13)

"#]]);
    }
    let shown = home.brig(["task", "show", "1"]).assert().code(0);
    shown.stdout_eq(str![[r#"
Task 1: Look into caching
State: claimed, stuck
...
Said to be stuck:
[..]
--- begin text by Worker ada, [..] ---
The reset before the Task failed: could not list [HOME]/agent/.claude/projects: Permission denied (os error 13)
--- end text by Worker ada, [..] ---

- What is there?

"#]]);
    fs::set_permissions(locked, fs::Permissions::from_mode(0o700)).unwrap();
    run_as(&home, ada, &["next"]).code(0).stdout_eq(str![[r#"
accepted
Newly claimed: the reset ran, and [HOME]/agent/workspace is empty
Task 1: Look into caching
Kind: report
Priority: normal
Stage: plan
Accepted next: plan
...
"#]]);
    assert_eq!(agent.what_is_left(), [false, false, true]);
    let listed = home.brig(["task", "list"]).assert().code(0);
    listed.stdout_eq("1  claimed by ada, plan  web  Look into caching\n");
}

#[test]
fn of_the_runs_at_the_same_time_only_one_resets() {
    let home = new_home().unwrap();
    let ada = &live_workers_with_no_repository(home.paths(), &["ada"]).unwrap()[0];
    let _coordinator = start_with_a_project(&home).unwrap();
    add_report(&home, "Look into caching", &[]);
    Agent::leaves_files_in(&home).unwrap();
    let url = format!("http://127.0.0.1:{}", ada.port);
    let starts = thread::scope(|scope| {
        let runs: Vec<_> = (0..8)
            .map(|_| scope.spawn(|| brig_worker(&home, &url, &ada.token).arg("next").output()))
            .collect();
        let outputs = runs.into_iter().map(|run| run.join().unwrap().unwrap());
        outputs
            .map(|output| String::from_utf8(output.stdout).unwrap())
            .collect::<Vec<_>>()
    });
    let count = |start: &str| starts.iter().filter(|text| text.contains(start)).count();
    assert_eq!(count("\nNewly claimed: "), 1, "{starts:?}");
    assert_eq!(count("\nResumed: "), 7, "{starts:?}");
}

#[test]
fn outside_a_sandbox_nothing_is_claimed_or_deleted() {
    let home = new_home().unwrap();
    let ada = &live_workers_with_no_repository(home.paths(), &["ada"]).unwrap()[0];
    let _coordinator = start_with_a_project(&home).unwrap();
    add_report(&home, "Look into caching", &[]);
    let agent = Agent::leaves_files_in(&home).unwrap();
    let url = format!("http://127.0.0.1:{}", ada.port);
    brig_worker(&home, &url, &ada.token)
        .env_remove("SANDBOX_NAME")
        .arg("next")
        .assert()
        .code(2)
        .stdout_eq("")
        .stderr_eq(str![[r#"
error: this is not a Sandbox, and the command deletes files that only a Sandbox can lose

"#]]);
    assert_eq!(agent.what_is_left(), [true, true, true]);
    run_as(&home, ada, &["check-in"])
        .code(0)
        .stdout_eq(str![[r#"
accepted
Holds no Task

"#]]);
}

#[test]
fn a_worker_with_a_repository_claims_nothing_yet() {
    let home = new_home().unwrap();
    let worker = one_live_worker(home.paths()).unwrap();
    let _coordinator = start_with_a_project(&home).unwrap();
    add_report(&home, "Look into caching", &[]);
    let agent = Agent::leaves_files_in(&home).unwrap();
    let url = format!("http://127.0.0.1:{}", worker.port);
    brig_worker(&home, &url, &worker.token)
        .arg("next")
        .assert()
        .code(1)
        .stdout_eq("")
        .stderr_eq(str![[r#"
error: this Worker is made for the Repository brig, and this version of brig-worker cannot reset a clone: no Task was asked for

"#]]);
    assert_eq!(agent.what_is_left(), [true, true, true]);
    home.brig(["task", "list", "--state", "claimed"])
        .assert()
        .code(0)
        .stdout_eq("");
}
