use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use brig_domain::{CommitId, TaskId, UncheckedBaseWait};
use brig_proto::host::{Priority, TaskKind};
use brig_proto::worker::ChecksResult;
use jiff::Timestamp;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::task::yield_now;

use crate::Clock;
use crate::claims::tests::{add_in, cancel, start};
use crate::git::{FetchOriginError, OnOrigin, RegisteredCheckout, fetch_origin_for};
use crate::implementing::tests::{Building, git, is_alive, until, write_program};
use crate::moves::tests::{PASS, SAFE};
use crate::verdicts::tests::{OPEN, says};

const HIDDEN: &str = "refs/brig/origin/default";

struct Upstream {
    building: Building,
    path: PathBuf,
}

impl Upstream {
    async fn of(clock: Clock) -> Self {
        let building = Building::planning(clock, &["schema"]).await;
        let path = building.directory.path().join("upstream");
        git(
            building.directory.path(),
            &["clone", "--quiet", "--bare", "sandbox", "upstream"],
        );
        let address = path.to_str().unwrap();
        git(&building.checkout(), &["remote", "add", "origin", address]);
        Self { building, path }
    }

    fn moves_on(&self, file: &str) -> String {
        let building = &self.building;
        git(
            &building.sandbox(),
            &["checkout", "--quiet", &building.start],
        );
        let newer = building.commits(&[(file, "a\n")]);
        let to = format!("+{newer}:refs/heads/main");
        git(
            &building.sandbox(),
            &["push", "--quiet", "../upstream", &to],
        );
        newer
    }

    fn answers_with(&self, script: &str) {
        let program = self.building.directory.path().join("origin");
        let here = self.building.directory.path().display();
        let script = format!("#!/bin/sh\nHERE='{here}'\n{script}\n");
        write_program(&program, &script);
        let program = program.to_str().unwrap();
        let setting = "remote.origin.uploadpack";
        git(&self.building.checkout(), &["config", setting, program]);
    }

    fn asked(&self) -> usize {
        let asked = fs::read_to_string(self.building.directory.path().join("asked"));
        asked.unwrap_or_default().lines().count()
    }

    async fn fetches_for(&self, base: &str) -> Result<(), FetchOriginError> {
        let base = base.parse().unwrap();
        fetch_origin_for(&self.building.checkout(), &base).await
    }

    fn hidden(&self) -> String {
        git(&self.building.checkout(), &["rev-parse", HIDDEN])
    }

    fn all_but_the_hidden_ref(&self) -> Vec<(PathBuf, Vec<u8>)> {
        let mut waiting = vec![self.building.checkout()];
        let mut files = Vec::new();
        while let Some(directory) = waiting.pop() {
            for entry in fs::read_dir(directory).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() && !path.ends_with(".git/objects") {
                    waiting.push(path);
                } else if path.is_file() && !path.ends_with(Path::new(HIDDEN)) {
                    let text = fs::read(&path).unwrap();
                    files.push((path, text));
                }
            }
        }
        files.sort();
        files
    }
}

#[tokio::test]
async fn a_base_is_checked_once_the_default_branch_of_origin_is_fetched() {
    let of = Upstream::of(Clock::system()).await;
    let building = &of.building;
    let newer = of.moves_on("newer");
    let head = building.commits(&[("schema", "a\n")]);
    let built = building.implement("schema", Some(&newer), &head).await;
    built.unwrap();
    assert!(
        building.shows().await[0]
            .implemented
            .as_ref()
            .unwrap()
            .is_base_unchecked
    );
    of.fetches_for(&newer).await.unwrap();
    assert_eq!(of.hidden(), newer);
    let checked = building.check("schema", &head, ChecksResult::Pass).await;
    checked.unwrap();
    building.review("schema", &[PASS, SAFE]).await.unwrap();
    let opened = building.recommends(OPEN, vec![says("schema", Some(&head))]);
    opened.await.unwrap();
    assert_eq!(building.objects_of_failed_fetches(), 0);
}

#[tokio::test]
async fn a_tag_or_a_branch_does_not_pass_for_the_hidden_ref() {
    let of = Upstream::of(Clock::system()).await;
    let checkout = of.building.checkout();
    let hidden = of.moves_on("hidden");
    let newest = of.moves_on("newest");
    let base = hidden.parse().unwrap();
    let to = format!("{hidden}:refs/tags/{HIDDEN}");
    git(
        &of.building.sandbox(),
        &["push", "--quiet", "../checkout", &to],
    );
    for name in [format!("refs/heads/{HIDDEN}"), format!("{HIDDEN}/more")] {
        git(&checkout, &["update-ref", &name, &hidden]);
        let clock = Clock::system();
        let registered = RegisteredCheckout::at(&clock, &checkout);
        assert_eq!(registered.look_for(&base, &[]).await, OnOrigin::No);
        git(&checkout, &["update-ref", "-d", &name]);
    }
    of.fetches_for(&hidden).await.unwrap();
    let exact = ["for-each-ref", "--format=%(objectname)", HIDDEN];
    assert_eq!(git(&checkout, &exact), newest);
}

#[tokio::test]
async fn a_hidden_ref_that_cannot_be_read_makes_the_look_fail() {
    let of = Upstream::of(Clock::system()).await;
    let checkout = of.building.checkout();
    let base = of.building.start.parse().unwrap();
    let hidden = checkout.join(".git").join(HIDDEN);
    fs::create_dir_all(hidden.parent().unwrap()).unwrap();
    let clock = Clock::system();
    let registered = RegisteredCheckout::at(&clock, &checkout);
    assert_eq!(registered.look_for(&base, &[]).await, OnOrigin::Yes);
    for broken in ["no id\n", "1234567890123456789012345678901234567890\n"] {
        fs::write(&hidden, broken).unwrap();
        assert_eq!(registered.look_for(&base, &[]).await, OnOrigin::NotKnown);
    }
}

#[tokio::test]
async fn nothing_that_git_starts_may_ask_for_a_password() {
    let of = Upstream::of(Clock::system()).await;
    let checkout = of.building.checkout();
    let directory = of.building.directory.path();
    let (asked, program) = (directory.join("asked"), directory.join("asks"));
    let script = format!("#!/bin/sh\nenv > '{}'\nexit 1\n", asked.display());
    write_program(&program, &script);
    let program = program.to_str().unwrap();
    let (prompted, prompts) = (directory.join("prompted"), directory.join("prompts"));
    write_program(
        &prompts,
        &format!("#!/bin/sh\ntouch '{}'\n", prompted.display()),
    );
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let https = format!("http://{}/brig", listener.local_addr().unwrap());
    let wants_a_password = async {
        loop {
            let (mut stream, _) = listener.accept().await.unwrap();
            let _ = stream.read(&mut [0; 4096]).await;
            let answer = "HTTP/1.1 401 No\r\nWWW-Authenticate: Basic realm=\"brig\"\r\n\
                          Content-Length: 0\r\nConnection: close\r\n\r\n";
            let _ = stream.write_all(answer.as_bytes()).await;
        }
    };
    for (setting, value) in [
        ("http.proxy", ""),
        ("credential.helper", ""),
        ("credential.helper", program),
        ("core.askPass", prompts.to_str().unwrap()),
        ("core.sshCommand", program),
    ] {
        git(&checkout, &["config", "--add", setting, value]);
    }
    let fetches = async {
        for (address, settings) in [
            (&*https, &["'credential.interactive=false'"][..]),
            ("ssh://origin.invalid/brig", &[]),
        ] {
            git(&checkout, &["remote", "set-url", "origin", address]);
            let failed = of.fetches_for(&of.moves_on("newer")).await.unwrap_err();
            let told = fs::read_to_string(&asked).unwrap();
            fs::remove_file(&asked).unwrap();
            for setting in [
                "GIT_TERMINAL_PROMPT=0",
                "GCM_INTERACTIVE=never",
                "GIT_ASKPASS=",
                "SSH_ASKPASS=false",
                "SSH_ASKPASS_REQUIRE=force",
            ] {
                assert!(told.lines().any(|line| line == setting), "{setting}");
            }
            for setting in settings {
                assert!(told.replace("'='", "=").contains(setting), "{told}");
            }
            assert!(!prompted.exists(), "{failed}");
        }
    };
    tokio::select! {
        () = fetches => {}
        () = wants_a_password => {}
    }
}

#[tokio::test]
async fn nothing_else_in_the_checkout_changes_whatever_is_set_there() {
    let of = Upstream::of(Clock::system()).await;
    let checkout = of.building.checkout();
    for (setting, value) in [
        ("remote.origin.followRemoteHEAD", "always"),
        ("remote.origin.fetch", "+refs/heads/*:refs/mine/*"),
        ("remote.origin.prune", "true"),
        ("remote.origin.tagOpt", "--tags"),
        ("fetch.writeCommitGraph", "true"),
        ("maintenance.auto", "true"),
        ("gc.autoPackLimit", "1"),
    ] {
        git(&checkout, &["config", "--add", setting, value]);
    }
    let runs = of.building.directory.path().join("a-hook-ran");
    for hook in ["reference-transaction", "post-checkout"] {
        let script = format!("#!/bin/sh\ntouch '{}'\n", runs.display());
        fs::create_dir_all(checkout.join(".git/hooks")).unwrap();
        write_program(&checkout.join(".git/hooks").join(hook), &script);
    }
    let _ = fs::remove_file(&runs);
    let before = of.all_but_the_hidden_ref();
    for file in ["one", "two"] {
        let newer = of.moves_on(file);
        git(&of.path, &["tag", file, &newer]);
        of.fetches_for(&newer).await.unwrap();
        assert_eq!(of.hidden(), newer);
    }
    git(&of.path, &["branch", "--move", "main", "trunk"]);
    let gone = of.building.commits(&[("gone", "a\n")]);
    let to = format!("+{gone}:refs/heads/trunk");
    git(
        &of.building.sandbox(),
        &["push", "--quiet", "../upstream", &to],
    );
    of.fetches_for(&gone).await.unwrap();
    assert_eq!(of.hidden(), gone, "the default branch has another name");
    assert_eq!(of.all_but_the_hidden_ref(), before);
    assert!(!runs.exists());
}

#[tokio::test]
async fn origin_is_asked_once_when_two_fetch_at_once_and_not_for_a_base_it_had() {
    let of = Upstream::of(Clock::system()).await;
    let newer = of.moves_on("newer");
    of.answers_with("echo asked >> \"$HERE/asked\"; exec git upload-pack \"$1\"");
    let (one, other) = tokio::join!(of.fetches_for(&newer), of.fetches_for(&newer));
    one.unwrap();
    other.unwrap();
    assert_eq!(of.asked(), 1, "a fetch is one connection");
    of.fetches_for(&of.building.start).await.unwrap();
    assert_eq!(of.asked(), 1);
}

#[tokio::test]
async fn a_fetch_that_fails_says_why_and_leaves_nothing() {
    let of = Upstream::of(Clock::system()).await;
    let newer = of.moves_on("newer");
    of.answers_with("echo asked >> \"$HERE/asked\"; echo 'not today' >&2; exit 1");
    let failed = of.fetches_for(&newer).await.unwrap_err().to_string();
    let reason = "not today fatal: Could not read from remote repository. Please make sure you have \
                  the correct access rights and the repository exists.";
    assert_eq!(failed, reason);
    assert_eq!(of.building.objects_of_failed_fetches(), 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_fetch_that_hangs_is_ended_after_a_minute_and_leaves_nothing() {
    let (time, clock) = Clock::set_at(Timestamp::UNIX_EPOCH);
    let of = Upstream::of(clock.clone()).await;
    let base: CommitId = of.moves_on("newer").parse().unwrap();
    of.answers_with("sleep 1000 & echo $! $$ > \"$HERE/processes\"; wait");
    let checkout = of.building.checkout();
    let fetch = tokio::spawn(async move {
        let registered = RegisteredCheckout::at(&clock, &checkout);
        registered
            .fetch_origin(&base)
            .await
            .unwrap_err()
            .to_string()
    });
    let here = of.building.directory.path();
    let processes = || fs::read_to_string(here.join("processes")).unwrap_or_default();
    until(|| processes().ends_with('\n')).await;
    assert_eq!(of.building.objects_of_failed_fetches(), 1);
    time.pass(Duration::from_millis(59_999));
    yield_now().await;
    assert!(!fetch.is_finished());
    time.pass(Duration::from_millis(1));
    assert_eq!(fetch.await.unwrap(), "it took longer than 60 seconds");
    for process in processes().split_whitespace() {
        until(|| !is_alive(process)).await;
    }
    assert_eq!(of.building.objects_of_failed_fetches(), 0);
    let hidden = of.building.checkout().join(".git").join(HIDDEN);
    assert!(!hidden.exists());
}

#[tokio::test]
async fn one_that_waits_a_minute_for_another_says_nothing() {
    let (time, clock) = Clock::set_at(Timestamp::UNIX_EPOCH);
    let of = Upstream::of(clock.clone()).await;
    let base: CommitId = of.moves_on("newer").parse().unwrap();
    let checkout = of.building.checkout();
    let held = File::open(checkout.join(".git/objects")).unwrap();
    held.try_lock().unwrap();
    let registered = RegisteredCheckout::at(&clock, &checkout);
    let passes = async {
        loop {
            time.pass(Duration::from_secs(1));
            Clock::system().sleep(Duration::from_millis(2)).await;
        }
    };
    tokio::select! {
        waited = registered.fetch_origin(&base) => waited.unwrap(),
        () = passes => {}
    }
    assert!(!checkout.join(".git").join(HIDDEN).exists());
}

#[tokio::test]
async fn a_wait_for_an_unchecked_base_ends_with_each_new_one_of_any_task() {
    let of = Upstream::of(Clock::system()).await;
    let mut building = of.building;
    let wait_after = |known: Option<(i64, &str)>| {
        let known = known.map(|(task, base)| (TaskId(task), base.parse().unwrap()));
        let coordinator = Arc::clone(&building.served.coordinator);
        tokio::spawn(async move {
            let name = "ada".parse().unwrap();
            let wait = UncheckedBaseWait { name, known };
            let found = coordinator.wait_for_unchecked_base(&wait).await.unwrap();
            (found.task.0, found.base.to_string())
        })
    };
    let first = building.task;
    let waits = wait_after(None);
    building
        .implement_first(&building.commits(&[("known", "a\n")]))
        .await
        .unwrap();
    yield_now().await;
    assert!(!waits.is_finished());
    git(
        &building.sandbox(),
        &["checkout", "--quiet", &building.start],
    );
    let other = building.commits(&[("other", "a\n")]);
    let on_other = building.commits(&[("on-other", "a\n")]);
    building
        .implement("schema", Some(&other), &on_other)
        .await
        .unwrap();
    assert_eq!(waits.await.unwrap(), (first, other.clone()));

    let waits = wait_after(Some((first, &other)));
    cancel(building.coordinator(), first).await.unwrap();
    let second = add_in(
        building.coordinator(),
        "brig",
        TaskKind::PullRequest,
        Priority::Normal,
    )
    .await;
    assert_eq!(start(building.coordinator(), building.worker).await, second);
    building.task = second;
    building.plans(&["schema"]).await;
    assert!(!waits.is_finished());
    building
        .implement("schema", Some(&other), &on_other)
        .await
        .unwrap();
    assert_eq!(waits.await.unwrap(), (second, other));
}
