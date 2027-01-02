use std::fs;
use std::process::Command;
use std::time::Duration;

use brig_domain::{Cause, CommitId, TaskState};
use brig_proto::host::{Priority, TaskKind};
use brig_proto::worker::{self, ChecksResult, RefusalReason};
use jiff::Timestamp;

use crate::Clock;
use crate::claims::WorkerCallError;
use crate::claims::tests::{add_in, execute, live_in, start};
use crate::git::{OnOrigin, RegisteredCheckout};
use crate::implementing::tests::{Building, ORIGIN_HEAD, ORIGIN_MAIN, git};
use crate::moves::tests::{PASS, SAFE};
use crate::opening::{add_on_top_of, opens};
use crate::server::tests::register_repository;
use crate::verdicts::tests::{OPEN, REVIEW_FIRST, says};

const NOT_CHECKED: Cause = Cause::BaseNotChecked;

impl Building {
    fn goes_to(&self, commit: &str) {
        git(&self.sandbox(), &["checkout", "--quiet", commit]);
    }

    fn commits_on(&self, base: &str, file: &str) -> String {
        self.goes_to(base);
        self.commits(&[(file, "a\n")])
    }

    fn checkout_learns_of(&self, commit: &str) {
        let to = format!("+{commit}:{ORIGIN_MAIN}");
        git(&self.sandbox(), &["push", "--quiet", "../checkout", &to]);
    }

    async fn is_unchecked(&self) -> bool {
        let changes = self.shows().await;
        let unchecked = changes.iter().map(|change| {
            let built = change.implemented.as_ref();
            built.is_some_and(|built| built.is_base_unchecked)
        });
        let unchecked: Vec<_> = unchecked.collect();
        assert!(!unchecked[1..].contains(&true), "{unchecked:?}");
        unchecked[0]
    }

    async fn builds_from(&self, base: &str, change: &str) -> (String, bool) {
        let count = self.count_of_moves().await;
        let head = self.commits_on(base, &format!("{change}{count}"));
        let built = self.implement(change, Some(base), &head).await;
        built.unwrap();
        (head, self.is_unchecked().await)
    }

    async fn gets_through_checks(&self, change: &str, head: &str) {
        let checked = self.check(change, head, ChecksResult::Pass).await;
        checked.unwrap();
        self.review(change, &[PASS, SAFE]).await.unwrap();
    }

    async fn is_sent_to_review(&self, change: &str, head: &str) {
        let refused = self.recommends(OPEN, vec![says(change, Some(head))]).await;
        let refusal = refusal(refused.map(drop));
        assert_eq!(refusal.reason(), RefusalReason::CauseForReview);
        let expected = worker::CausesOfChange {
            change: Some(change.into()),
            said_by_worker: vec![],
            found_by_coordinator: vec![worker::Cause::BaseNotChecked.into()],
        };
        assert_eq!(refusal.causes, [expected]);
        let given = self.recommends(REVIEW_FIRST, vec![says(change, Some(head))]);
        given.await.unwrap();
        let causes = self.verdict().await.unwrap().causes;
        let causes: Vec<_> = causes.into_iter().flat_map(|it| it.causes).collect();
        assert_eq!(causes, [NOT_CHECKED]);
        assert_eq!(self.standing().await.0, TaskState::WaitingForReview);
    }

    async fn is_to_open_with(&self, change: &str, head: &str) {
        let given = self.recommends(OPEN, vec![says(change, Some(head))]).await;
        given.unwrap();
    }

    async fn goes_on_with(&mut self, task: i64, changes: &[&str]) {
        assert_eq!(start(self.coordinator(), self.worker).await, task);
        self.task = task;
        self.plans(changes).await;
    }

    fn names_its_default_branch_in_a_pipe(&self) {
        let named = self.checkout().join(".git").join(ORIGIN_HEAD);
        fs::remove_file(&named).unwrap();
        let made = Command::new("mkfifo").arg(&named).status().unwrap();
        assert!(made.success());
    }

    fn everything_in_the_checkout(&self) -> [String; 5] {
        let checkout = self.checkout();
        let read = |name: &str| fs::read_to_string(checkout.join(".git").join(name)).unwrap();
        [
            read("config"),
            read("HEAD"),
            git(&checkout, &["status", "--porcelain", "--ignored"]),
            git(
                &checkout,
                &["for-each-ref", "refs/heads", "refs/tags", "refs/remotes"],
            ),
            git(&checkout, &["symbolic-ref", ORIGIN_HEAD]),
        ]
    }
}

fn refusal(refused: Result<(), WorkerCallError>) -> worker::Refusal {
    match refused {
        Err(WorkerCallError::Refused { refusal, .. }) => *refusal,
        other => panic!("{other:?}"),
    }
}

#[tokio::test]
async fn a_base_on_the_default_branch_of_origin_is_accepted_wherever_it_is_on_it() {
    let building = Building::of(&["schema"]).await;
    let (_, is_unchecked) = building.builds_from(&building.start, "schema").await;
    assert!(!is_unchecked, "it is the last one");
    let middle = building.commits_on(&building.start, "middle");
    let last = building.commits_on(&middle, "last");
    building.checkout_learns_of(&last);
    for base in [&last, &middle, &building.start] {
        let (head, is_unchecked) = building.builds_from(base, "schema").await;
        assert!(!is_unchecked);
        building.gets_through_checks("schema", &head).await;
    }
    let head = building.shows().await[0].implemented.clone().unwrap().head;
    building.is_to_open_with("schema", &head).await;
}

#[tokio::test]
async fn a_base_the_checkout_does_not_know_is_sent_to_review_and_the_work_goes_on() {
    let building = Building::of(&["schema"]).await;
    let before = building.everything_in_the_checkout();
    let newer = building.commits_on(&building.start, "newer");
    let (head, is_unchecked) = building.builds_from(&newer, "schema").await;
    assert!(is_unchecked);
    building.gets_through_checks("schema", &head).await;
    building.is_sent_to_review("schema", &head).await;
    assert_eq!(building.everything_in_the_checkout(), before);
    building.is_approved().await;
    building.opens(&[opens("schema", 7, &head)]).await.unwrap();
}

#[tokio::test]
async fn a_base_is_looked_for_again_at_the_verdict() {
    let building = Building::of(&["schema"]).await;
    let newer = building.commits_on(&building.start, "newer");
    let (head, is_unchecked) = building.builds_from(&newer, "schema").await;
    assert!(is_unchecked);
    building.gets_through_checks("schema", &head).await;
    building.checkout_learns_of(&newer);
    let refused = building
        .recommends(REVIEW_FIRST, vec![says("schema", Some(&head))])
        .await;
    let refused = refusal(refused.map(drop));
    assert_eq!(refused.reason(), RefusalReason::NoCauseForReview);
    assert!(building.is_unchecked().await, "a Refusal changes nothing");
    building.is_to_open_with("schema", &head).await;
    assert!(!building.is_unchecked().await);
}

#[tokio::test]
async fn the_default_branch_is_the_one_the_checkout_names() {
    let building = Building::of(&["schema"]).await;
    let checkout = building.checkout();
    let trunk = building.commits_on(&building.start, "trunk");
    let to = format!("{trunk}:refs/remotes/origin/trunk");
    let sandbox = building.sandbox();
    git(&sandbox, &["push", "--quiet", "../checkout", &to]);
    let local = format!("{trunk}:refs/heads/trunk");
    git(&sandbox, &["push", "--quiet", "../checkout", &local]);
    assert!(building.builds_from(&trunk, "schema").await.1);
    let passes = "refs/tags/refs/remotes/origin/passed-off";
    git(&checkout, &["update-ref", passes, &trunk]);
    for (named, is_unchecked) in [
        ("refs/heads/trunk", true),
        ("refs/remotes/origin/gone", true),
        ("refs/remotes/origin/passed-off", true),
        ("refs/remotes/origin/trunk", false),
    ] {
        git(&checkout, &["symbolic-ref", ORIGIN_HEAD, named]);
        let found = building.builds_from(&trunk, "schema").await.1;
        assert_eq!(found, is_unchecked, "{named}");
        execute(building.coordinator(), "DELETE FROM checked_bases").await;
    }
    git(&checkout, &["symbolic-ref", "--delete", ORIGIN_HEAD]);
    let passes = format!("refs/tags/{ORIGIN_HEAD}");
    git(&checkout, &["symbolic-ref", &passes, ORIGIN_MAIN]);
    assert!(building.builds_from(&building.start, "schema").await.1);
}

#[tokio::test]
async fn a_base_that_was_checked_stays_so_when_the_default_branch_is_forced_elsewhere() {
    let building = Building::of(&["schema"]).await;
    let old = building.commits_on(&building.start, "old");
    building.checkout_learns_of(&old);
    assert!(!building.builds_from(&old, "schema").await.1);
    let new = building.commits_on(&building.start, "new");
    building.checkout_learns_of(&new);
    assert!(!building.is_unchecked().await);
    assert!(!building.builds_from(&old, "schema").await.1);
    assert!(!building.builds_from(&new, "schema").await.1);
}

#[tokio::test]
async fn nothing_a_worker_has_in_its_sandbox_passes_for_origin() {
    let building = Building::of(&["schema"]).await;
    let sandbox = building.sandbox();
    let hidden = building.commits_on(&building.start, "hidden");
    let head = building.commits_on(&hidden, "shown");
    for name in [
        ORIGIN_MAIN,
        "refs/heads/main",
        "refs/heads/origin/main",
        "refs/tags/origin/main",
        "refs/tags/refs/remotes/origin/main",
    ] {
        git(&sandbox, &["update-ref", name, &hidden]);
    }
    git(&sandbox, &["symbolic-ref", ORIGIN_HEAD, ORIGIN_MAIN]);
    let before = building.everything_in_the_checkout();
    let built = building.implement("schema", Some(&hidden), &head).await;
    built.unwrap();
    assert!(building.is_unchecked().await);
    assert_eq!(building.everything_in_the_checkout(), before);
}

#[tokio::test]
async fn replaced_and_grafted_commits_of_the_checkout_do_not_count() {
    let building = Building::of(&["schema"]).await;
    let checkout = building.checkout();
    let hidden = building.commits_on(&building.start, "hidden");
    let to = format!("{hidden}:refs/heads/elsewhere");
    git(
        &building.sandbox(),
        &["push", "--quiet", "../checkout", &to],
    );
    git(&checkout, &["replace", "--graft", &building.start, &hidden]);
    assert!(building.builds_from(&hidden, "schema").await.1);
    git(&checkout, &["replace", "--delete", &building.start]);
    let grafts = format!("{} {hidden}\n", building.start);
    fs::write(checkout.join(".git/info/grafts"), grafts).unwrap();
    assert!(building.builds_from(&hidden, "schema").await.1);
}

#[tokio::test]
async fn a_base_at_the_end_of_a_pull_request_of_a_dependency_is_accepted_however_it_is_merged() {
    let (mut building, heads) = Building::is_to_open(&["schema", "api"]).await;
    let first = building.task;
    let then = add_on_top_of(building.coordinator(), first).await;
    let opened = [opens("schema", 7, &heads[0]), opens("api", 8, &heads[1])];
    building.opens(&opened).await.unwrap();
    building.goes_on_with(then, &["schema"]).await;
    for base in &heads {
        assert!(!building.builds_from(base, "schema").await.1);
    }
    let between = building.commits_on(&heads[0], "between");
    assert!(building.builds_from(&between, "schema").await.1);

    let squashed = building.commits_on(&building.start, "squashed");
    building.checkout_learns_of(&squashed);
    let (head, is_unchecked) = building.builds_from(&heads[1], "schema").await;
    assert!(!is_unchecked);
    assert!(!building.builds_from(&squashed, "schema").await.1);
    let built = building.implement("schema", Some(&heads[1]), &head).await;
    built.unwrap();
    building.gets_through_checks("schema", &head).await;
    building.is_to_open_with("schema", &head).await;
}

#[tokio::test]
async fn a_pull_request_that_another_task_updated_is_accepted_at_each_end_it_had() {
    let (mut building, heads) = Building::is_to_open(&["schema"]).await;
    let first = building.task;
    let second = add_on_top_of(building.coordinator(), first).await;
    let third = add_on_top_of(building.coordinator(), first).await;
    building
        .opens(&[opens("schema", 7, &heads[0])])
        .await
        .unwrap();
    building.goes_on_with(second, &["schema"]).await;
    let (updated, is_unchecked) = building.builds_from(&heads[0], "schema").await;
    assert!(!is_unchecked, "it goes on with the branch");
    building.gets_through_checks("schema", &updated).await;
    building.is_to_open_with("schema", &updated).await;
    building
        .opens(&[opens("schema", 7, &updated)])
        .await
        .unwrap();
    building.goes_on_with(third, &["schema"]).await;
    for base in [&updated, &heads[0]] {
        assert!(!building.builds_from(base, "schema").await.1);
    }
}

#[tokio::test]
async fn a_pull_request_of_a_task_that_is_no_dependency_in_the_repository_is_not_accepted() {
    let (mut building, heads) = Building::is_to_open(&["schema"]).await;
    let first = building.task;
    let coordinator = building.coordinator();
    let then = add_on_top_of(coordinator, first).await;
    let kind = TaskKind::PullRequest;
    let alone = add_in(coordinator, "brig", kind, Priority::High).await;
    building
        .opens(&[opens("schema", 7, &heads[0])])
        .await
        .unwrap();
    building.goes_on_with(alone, &["schema"]).await;
    assert!(building.builds_from(&heads[0], "schema").await.1);

    let coordinator = building.coordinator();
    register_repository(coordinator, "tools").await;
    let moved = "UPDATE tasks SET repository_id = (SELECT id FROM repositories
                                                   WHERE name = 'tools')
                 WHERE id = 1";
    execute(coordinator, moved).await;
    let grace = live_in(&building.served.coordinator, "grace", "brig").await;
    let checkout = building.checkout();
    sqlx::query("UPDATE workers SET checkout = ?1 WHERE name = 'grace'")
        .bind(checkout.to_str().unwrap())
        .execute(building.coordinator().store.pool())
        .await
        .unwrap();
    let config = fs::read_to_string(checkout.join(".git/config")).unwrap();
    let of_ada = config.find("[remote \"sandbox-brig-ada\"]").unwrap();
    let of_grace = config[of_ada..].replace("brig-ada", "brig-grace");
    fs::write(checkout.join(".git/config"), config + &of_grace).unwrap();
    building.worker = grace;
    building.goes_on_with(then, &["schema"]).await;
    assert!(building.builds_from(&heads[0], "schema").await.1);
}

#[tokio::test]
async fn a_base_that_holds_what_the_change_had_is_refused_with_the_one_to_give() {
    let building = Building::of(&["schema"]).await;
    let (first, _) = building.builds_from(&building.start, "schema").await;
    let second = building.commits_on(&first, "second");
    let third = building.commits_on(&second, "third");
    for base in [&first, &second] {
        let refused = building.implement("schema", Some(base), &third).await;
        let refusal = refusal(refused.map(drop));
        assert_eq!(refusal.reason(), RefusalReason::BaseHoldsAnotherChange);
        assert_eq!(refusal.base.as_ref(), Some(&building.start));
        assert_eq!(refusal.change.as_deref(), Some("schema"));
    }
    let whole = building.implement("schema", Some(&building.start), &third);
    whole.await.unwrap();
    assert!(!building.is_unchecked().await);
}

#[tokio::test]
async fn a_corrected_base_inside_what_the_change_had_is_not_refused() {
    let building = Building::of(&["schema"]).await;
    let newer = building.commits_on(&building.start, "newer");
    let head = building.commits_on(&newer, "schema");
    for (base, is_unchecked) in [(&building.start, false), (&newer, true)] {
        let built = building.implement("schema", Some(base), &head).await;
        built.unwrap();
        assert_eq!(building.is_unchecked().await, is_unchecked);
    }
    building.checkout_learns_of(&head);
    assert!(!building.builds_from(&head, "schema").await.1, "merged");
}

#[tokio::test]
async fn the_base_of_the_change_that_a_revised_split_puts_first_is_checked() {
    let building = Building::of(&["schema", "api"]).await;
    let newer = building.commits_on(&building.start, "newer");
    let (schema, is_unchecked) = building.builds_from(&newer, "schema").await;
    assert!(is_unchecked);
    let api = building.commits_on(&schema, "api");
    building.implement("api", None, &api).await.unwrap();
    assert!(building.is_unchecked().await);
    building.splits_into(&["api"]).await;
    assert!(!building.is_unchecked().await, "it is due again");
    let (_, is_unchecked) = building.builds_from(&newer, "api").await;
    assert!(is_unchecked);
    let (head, is_unchecked) = building.builds_from(&building.start, "api").await;
    assert!(!is_unchecked);
    building.gets_through_checks("api", &head).await;
    building.is_to_open_with("api", &head).await;
}

#[tokio::test]
async fn another_base_after_a_send_back_is_checked_too() {
    let (building, _) = Building::waits_with_all_built().await;
    building.is_sent_back().await;
    let newer = building.commits_on(&building.start, "newer");
    assert!(building.builds_from(&newer, "schema").await.1);
    assert!(!building.builds_from(&building.start, "schema").await.1);
}

#[tokio::test]
async fn work_from_before_bases_were_checked_goes_through() {
    let forget = "DELETE FROM checked_bases";
    let (building, heads) = Building::is_to_open(&["schema"]).await;
    execute(building.coordinator(), forget).await;
    building
        .opens(&[opens("schema", 7, &heads[0])])
        .await
        .unwrap();

    let (building, heads) = Building::waits_with_all_built().await;
    execute(building.coordinator(), forget).await;
    building.is_approved().await;
    let opened = [opens("schema", 7, &heads[0]), opens("api", 8, &heads[1])];
    building.opens(&opened).await.unwrap();

    let building = Building::of(&["schema"]).await;
    let head = building.gets_through("schema", &[("a", "a\n")]).await;
    execute(building.coordinator(), forget).await;
    assert!(!building.is_unchecked().await, "nobody has looked");
    building.is_to_open_with("schema", &head).await;

    let building = Building::of(&["schema"]).await;
    let newer = building.commits_on(&building.start, "newer");
    let (head, _) = building.builds_from(&newer, "schema").await;
    building.gets_through_checks("schema", &head).await;
    execute(building.coordinator(), forget).await;
    assert!(!building.is_unchecked().await, "nobody has looked");
    building.is_sent_to_review("schema", &head).await;
    assert!(building.is_unchecked().await);
}

#[tokio::test]
async fn a_newer_base_after_a_build_that_held_nothing_is_not_refused() {
    let building = Building::of(&["schema"]).await;
    let start = &building.start;
    let nothing = building.implement("schema", Some(start), start);
    nothing.await.unwrap();
    let newer = building.commits_on(start, "newer");
    assert!(building.builds_from(&newer, "schema").await.1);
}

#[tokio::test]
async fn a_look_that_takes_too_long_sends_the_task_to_review() {
    let (time, clock) = Clock::set_at(Timestamp::UNIX_EPOCH);
    let building = Building::planning(clock, &["schema"]).await;
    let newer = building.commits_on(&building.start, "newer");
    let (head, _) = building.builds_from(&newer, "schema").await;
    building.gets_through_checks("schema", &head).await;
    building.checkout_learns_of(&newer);
    building.names_its_default_branch_in_a_pipe();
    let before = building.coordinator().clock.now();
    let passes = async {
        loop {
            time.pass(Duration::from_millis(100));
            Clock::system().sleep(Duration::from_millis(5)).await;
        }
    };
    let sent = building.is_sent_to_review("schema", &head);
    tokio::select! {
        () = sent => {}
        () = passes => {}
    }
    let took = building.coordinator().clock.now().duration_since(before);
    assert!(took.as_secs() >= 2 * 3, "two looks of three seconds");
}

#[tokio::test]
async fn a_base_is_not_refused_when_the_look_failed() {
    let building = Building::of(&["schema"]).await;
    let (first, _) = building.builds_from(&building.start, "schema").await;
    let head = building.commits_on(&first, "second");
    building.names_its_default_branch_in_a_pipe();
    building.sandbox_runs(
        "named=\"$HERE/checkout/.git/refs/remotes/origin/HEAD\"
         echo unreadable > \"$named\"; rm \"$named\"
         shift; exec git upload-pack \"$SANDBOX\"",
    );
    let built = building.implement("schema", Some(&first), &head).await;
    built.unwrap();
    assert!(building.is_unchecked().await);
}

#[tokio::test]
async fn a_look_fails_when_git_cannot_compare_the_base_with_the_default_branch() {
    let building = Building::of(&["schema"]).await;
    let (checkout, clock) = (building.checkout(), Clock::system());
    let registered = RegisteredCheckout::at(&clock, &checkout);
    let base: CommitId = building.start.parse().unwrap();
    let other = building.commits_on(&building.start, "other").parse();
    assert_eq!(registered.look_for(&base, &[]).await, OnOrigin::Yes);
    assert_eq!(
        registered.look_for(&other.unwrap(), &[]).await,
        OnOrigin::No
    );
    for newest in ["no id\n", "1234567890123456789012345678901234567890\n"] {
        fs::write(checkout.join(".git").join(ORIGIN_MAIN), newest).unwrap();
        assert_eq!(registered.look_for(&base, &[]).await, OnOrigin::NotKnown);
    }
}

#[tokio::test]
async fn the_base_to_give_is_one_that_is_not_refused_next() {
    let building = Building::of(&["schema", "api"]).await;
    let (schema, _) = building.builds_from(&building.start, "schema").await;
    let api = building.commits_on(&schema, "api");
    building.implement("api", None, &api).await.unwrap();
    let head = building.commits_on(&api, "more");
    let refused = building.implement("schema", Some(&api), &head).await;
    let refusal = refusal(refused.map(drop));
    assert_eq!(refusal.change.as_deref(), Some("api"));
    assert_eq!(refusal.base.as_ref(), Some(&building.start));
    let built = building.implement("schema", refusal.base.as_deref(), &head);
    built.await.unwrap();
}
