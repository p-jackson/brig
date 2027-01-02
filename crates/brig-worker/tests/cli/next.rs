use std::fs::{self, TryLockError};
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::time::{Duration, Instant};
use std::{process, thread};

use anyhow::{Context, Result};
use brig_testkit::{
    BrigHome, LiveWorker, RunningCoordinator, git, live_workers_with_no_repository, one_live_worker,
};
use snapbox::cmd::Command;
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
    listed.stdout_eq("1  claimed by ada, plan  web  -  Look into caching\n");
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
    run_as(&home, ada, &["check-in"]).code(0).stdout_eq("");
}

pub struct AgentWithAClone {
    pub home: BrigHome,
    pub worker: LiveWorker,
    pub clone: PathBuf,
    _coordinator: RunningCoordinator,
}

impl AgentWithAClone {
    pub fn new() -> Result<Self> {
        Self::under(BrigHome::start_coordinator)
    }

    pub fn under(start: impl FnOnce(&BrigHome) -> Result<RunningCoordinator>) -> Result<Self> {
        let home = new_home()?;
        let worker = one_live_worker(home.paths())?;
        let coordinator = start(&home)?;
        home.brig(["project", "add", "web"]).assert().code(0);
        let clone = home.path().join("clone");
        git(
            home.path(),
            ["clone", "--quiet", "checkouts/brig", "origin"],
        )?;
        let origin = home.path().join("origin");
        git(&origin, ["config", "receive.autoGC", "false"])?;
        git(home.path(), ["clone", "--quiet", "origin", "clone"])?;
        Ok(Self {
            home,
            worker,
            clone,
            _coordinator: coordinator,
        })
    }

    pub fn runs(&self, arguments: &[&str]) -> Command {
        let url = format!("http://127.0.0.1:{}", self.worker.port);
        brig_worker(&self.home, &url, &self.worker.token)
            .env("WORKSPACE_DIR", &self.clone)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .args(arguments)
    }

    pub fn next(&self) -> Command {
        self.runs(&["next"])
    }

    fn works_and_leaves_it_all(&self) -> Result<()> {
        let git = |arguments: &[&str]| git(&self.clone, arguments);
        git(&["checkout", "--quiet", "-b", "feature"])?;
        fs::write(self.clone.join("README.md"), "stashed")?;
        git(&["stash"])?;
        fs::write(self.clone.join("README.md"), "edited")?;
        fs::write(self.clone.join("notes.md"), "untracked")?;
        fs::write(self.clone.join(".env"), "ignored")?;
        fs::write(self.clone.join(".git/gh-stack"), "{}")?;
        Ok(())
    }

    fn what_is_left(&self) -> Result<String> {
        let mut left = String::new();
        for arguments in [
            &["status", "--short", "--branch", "--ignored"][..],
            &["for-each-ref", "--format=%(refname)"],
        ] {
            let output = self.home.command("git").current_dir(&self.clone);
            let output = output.args(arguments).output()?;
            left.push_str(&String::from_utf8(output.stdout)?);
        }
        if self.clone.join(".git/gh-stack").exists() {
            left.push_str("gh-stack\n");
        }
        Ok(left)
    }
}

const WORK: &str = "\
## feature
 M README.md
?? notes.md
!! .env
refs/heads/feature
refs/heads/main
refs/remotes/origin/HEAD
refs/remotes/origin/main
refs/stash
gh-stack
";

const NO_WORK: &str = "\
## HEAD (no branch)
!! .env
refs/remotes/origin/HEAD
refs/remotes/origin/main
";

#[test]
fn a_newly_claimed_task_starts_from_a_clean_clone_and_a_resumed_one_does_not() {
    let agent = AgentWithAClone::new().unwrap();
    let home = &agent.home;
    home.brig(["task", "add", "--project", "web", "--kind", "pull-request"])
        .args(["--repo", "brig", "--title", "Cache the answers"])
        .args(["--description", "- For a minute"])
        .assert()
        .code(0);
    let carried = Agent::leaves_files_in(home).unwrap();
    agent.works_and_leaves_it_all().unwrap();
    assert_eq!(agent.what_is_left().unwrap(), WORK);
    agent
        .next()
        .assert()
        .code(0)
        .stderr_eq("")
        .stdout_eq(str![[r#"
accepted
Newly claimed: the clone was reset, and [HOME]/clone is at origin/main with no local branch
Task 1: Cache the answers
Kind: pull-request
Repository: brig
Priority: normal
Stage: plan
Accepted next: plan

- For a minute

"#]]);
    assert_eq!(agent.what_is_left().unwrap(), NO_WORK);
    assert_eq!(carried.what_is_left(), [true, false, true]);

    let carried = Agent::leaves_files_in(home).unwrap();
    agent.works_and_leaves_it_all().unwrap();
    let origin = home.path().join("origin");
    fs::rename(&origin, home.path().join("away")).unwrap();
    agent
        .next()
        .assert()
        .code(0)
        .stderr_eq("")
        .stdout_eq(str![[r#"
accepted
Resumed: this Worker held the Task already
Task 1: Cache the answers
...
"#]]);
    assert_eq!(
        agent.what_is_left().unwrap(),
        WORK.replace("refs/heads/main\n", "")
    );
    assert_eq!(carried.what_is_left(), [true, true, true]);
}

#[test]
fn a_worker_with_a_repository_is_handed_its_report_tasks_and_those_that_name_none() {
    let agent = AgentWithAClone::new().unwrap();
    let home = &agent.home;
    add_report(home, "Look into caching", &["--repo", "brig"]);
    add_report(home, "Compare the two", &[]);
    for (id, title) in [("1", "Look into caching"), ("2", "Compare the two")] {
        agent
            .next()
            .assert()
            .code(0)
            .stderr_eq("")
            .stdout_eq(format!(
                "accepted\n\
             Newly claimed: the clone was reset, and [HOME]/clone is at origin/main with no local \
             branch\n\
             Task {id}: {title}\n...\n"
            ));
        home.brig(["task", "cancel", id]).assert().code(0);
    }
}

#[test]
fn a_clone_that_cannot_be_reset_leaves_the_worker_stuck_until_it_can() {
    let agent = AgentWithAClone::new().unwrap();
    let home = &agent.home;
    add_report(home, "Look into caching", &[]);
    agent.works_and_leaves_it_all().unwrap();
    let (origin, away) = (home.path().join("origin"), home.path().join("away"));
    fs::rename(&origin, &away).unwrap();
    agent.next().assert().code(1).stdout_eq("").stderr_eq(str![[r#"
error: the reset failed, so Task 1 was not started and is marked stuck: `git fetch` ended with exit status: 128: fatal: '[HOME]/origin' does not appear to be a git repository
...
"#]]);
    agent
        .next()
        .env_remove("WORKSPACE_DIR")
        .assert()
        .code(1)
        .stdout_eq("")
        .stderr_eq(str![[r#"
error: the reset failed, so Task 1 was not started and is marked stuck: WORKSPACE_DIR does not say where the clone is

"#]]);
    let shown = home.brig(["task", "show", "1"]).assert().code(0);
    shown.stdout_eq(str![[r#"
Task 1: Look into caching
State: claimed, stuck
...
The reset before the Task failed: `git fetch` ended with exit status: 128: fatal: '[HOME]/origin' does not appear to be a git repository[..]
...
"#]]);
    fs::rename(&away, &origin).unwrap();
    agent
        .next()
        .assert()
        .code(0)
        .stderr_eq("")
        .stdout_eq(str![[r#"
accepted
Newly claimed: the clone was reset, and [HOME]/clone is at origin/main with no local branch
Task 1: Look into caching
...
"#]]);
    assert_eq!(agent.what_is_left().unwrap(), NO_WORK);
    let listed = home.brig(["task", "list"]).assert().code(0);
    listed.stdout_eq("1  claimed by brig-1, plan  web  -  Look into caching\n");
}

#[test]
fn a_run_waits_for_the_git_of_one_that_was_killed() {
    let agent = AgentWithAClone::new().unwrap();
    add_report(&agent.home, "Look into caching", &[]);
    let (begun, go) = (
        agent.home.path().join("begun"),
        agent.home.path().join("go"),
    );
    let slow = format!(
        "touch {}; until test -e {}; do sleep 0.01; done; git-upload-pack",
        begun.display(),
        go.display()
    );
    git(&agent.clone, ["config", "remote.origin.uploadpack", &slow]).unwrap();
    let url = format!("http://127.0.0.1:{}", agent.worker.port);
    let mut killed = process::Command::new(env!("CARGO_BIN_EXE_brig-worker"))
        .arg("next")
        .env("BRIG_COORDINATOR_URL", url)
        .env("BRIG_WORKER_TOKEN", &agent.worker.token)
        .env("SANDBOX_NAME", "test")
        .env("HOME", agent.home.path().join("agent"))
        .env("WORKSPACE_DIR", &agent.clone)
        .spawn()
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(20);
    while !begun.exists() {
        assert!(Instant::now() < deadline, "git was not started");
        thread::sleep(Duration::from_millis(5));
    }
    killed.kill().unwrap();
    killed.wait().unwrap();
    let lock = fs::File::open(agent.home.path().join("agent/.brig-worker.lock")).unwrap();
    assert!(matches!(lock.try_lock(), Err(TryLockError::WouldBlock)));
    fs::write(go, "").unwrap();
    agent.next().assert().code(0).stderr_eq("");
}
