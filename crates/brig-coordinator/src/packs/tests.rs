use std::os::unix::fs::PermissionsExt;
use std::time::SystemTime;

use tokio::task::yield_now;

use super::*;
use crate::claims::tests::{cancel, release, start};
use crate::implementing::tests::{Building, git, until};
use crate::{Clock, ClockHands};

pub struct Left {
    pub building: Building,
    pub head: String,
    hands: ClockHands,
}

impl Left {
    pub fn new(building: Building, head: String, hands: ClockHands) -> Self {
        Self {
            building,
            head,
            hands,
        }
    }

    async fn held() -> Self {
        let (hands, clock) = Clock::set_at(Clock::system().now());
        let building = Building::planning(clock, &["schema"]).await;
        let head = building.commits(&[("a", "a\n"), ("in/b", "b\n")]);
        building.implement_first(&head).await.unwrap();
        Self::new(building, head, hands)
    }

    async fn ended() -> Self {
        let left = Self::held().await;
        left.releases().await;
        left
    }

    async fn releases(&self) {
        let (coordinator, task) = (self.building.coordinator(), self.building.task);
        release(coordinator, task).await.unwrap();
    }

    fn objects(&self) -> PathBuf {
        self.building.checkout().join(".git/objects")
    }

    fn aside(&self) -> Option<PathBuf> {
        let entries = fs::read_dir(self.objects()).unwrap();
        let mut paths = entries.map(|entry| entry.unwrap().path());
        paths.find(|path| path.to_str().unwrap().contains(ASIDE) && path.join("pack").exists())
    }

    pub fn packs(&self) -> Vec<String> {
        let mut names: Vec<_> = files_in(&self.objects().join("pack"), "pack")
            .unwrap()
            .iter()
            .map(|path| path.file_stem().unwrap().to_str().unwrap().to_owned())
            .collect();
        names.sort();
        names
    }

    async fn recorded(&self) -> Vec<String> {
        let sql = "SELECT name FROM fetched_packs ORDER BY id";
        let pool = self.building.coordinator().store.pool();
        sqlx::query_scalar(sql).fetch_all(pool).await.unwrap()
    }

    async fn tidies_and(&self, meanwhile: impl AsyncFnOnce()) -> bool {
        let tidied = self.building.coordinator().tidy_up_packs();
        let settle = async {
            while self.aside().is_none() {
                yield_now().await;
            }
            meanwhile().await;
            self.hands.pass(SETTLES_WITHIN);
            std::future::pending::<()>().await;
        };
        tokio::select! {
            look_again_soon = tidied => look_again_soon,
            () = settle => unreachable!(),
        }
    }

    pub async fn tidies(&self) -> bool {
        self.tidies_and(async || {}).await
    }

    pub async fn would_go(&self) -> bool {
        let before = self.packs();
        let is_aside = async {
            while self.aside().is_none() {
                yield_now().await;
            }
        };
        let would_go = tokio::select! {
            _ = self.building.coordinator().tidy_up_packs() => false,
            () = is_aside => true,
        };
        assert_eq!(self.packs(), before);
        assert_eq!(self.aside(), None);
        would_go
    }

    fn git(&self, arguments: &[&str]) -> String {
        git(&self.building.checkout(), arguments)
    }

    fn is_whole(&self) {
        self.git(&["fsck", "--full", "--strict"]);
        assert_eq!(self.building.objects_of_failed_fetches(), 0);
    }

    fn pack(&self, extension: &str) -> PathBuf {
        let [name] = &self.packs()[..] else {
            panic!("there is not one pack");
        };
        self.objects()
            .join("pack")
            .join(format!("{name}.{extension}"))
    }
}

fn write(path: &Path, text: &str) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
}

#[tokio::test]
async fn the_packs_of_an_ended_task_go_and_no_other_object_does() {
    let left = Left::held().await;
    let fetched = left.packs();
    assert_eq!(fetched.len(), 1);
    assert_eq!(left.recorded().await, [&fetched[0]["pack-".len()..]]);

    let before = left.building.start.clone();
    write(&left.building.checkout().join("mine"), "mine\n");
    left.git(&["add", "."]);
    left.git(&["commit", "--quiet", "--message", "Mine"]);
    let list = left.git(&["rev-list", "--objects", "--no-object-names", "HEAD"]);
    let listed = left.building.directory.path().join("list");
    fs::write(&listed, list).unwrap();
    left.git(&["repack", "--quiet"]);
    left.git(&["reset", "--quiet", "--hard", &before]);
    left.git(&[
        "reflog",
        "expire",
        "--expire=now",
        "--expire-unreachable=now",
        "--all",
    ]);
    write(&left.building.checkout().join("loose"), "loose\n");
    let loose = left.git(&["hash-object", "-w", "loose"]);
    let others: Vec<_> = left
        .packs()
        .into_iter()
        .filter(|it| *it != fetched[0])
        .collect();
    assert_eq!(others.len(), 1);

    assert!(!left.would_go().await);
    left.releases().await;
    assert!(!left.tidies().await);
    assert_eq!(left.packs(), others);
    assert_eq!(left.recorded().await, [""; 0]);
    left.git(&["cat-file", "-e", &loose]);
    for id in fs::read_to_string(&listed).unwrap().lines() {
        left.git(&["cat-file", "-e", id]);
    }
    left.is_whole();
}

#[tokio::test]
async fn every_pack_of_a_claim_goes_at_once() {
    let left = Left::held().await;
    let head = left.building.commits(&[("a", "c\n")]);
    left.building.implement_first(&head).await.unwrap();
    assert_eq!(left.packs().len(), 2);
    left.git(&["branch", "mine", &left.head]);
    cancel(left.building.coordinator(), left.building.task)
        .await
        .unwrap();
    left.tidies().await;
    assert_eq!(left.packs().len(), 1);
    left.is_whole();
    left.git(&["branch", "--quiet", "-D", "mine"]);
    left.tidies().await;
    assert_eq!(left.packs(), [""; 0]);
    left.is_whole();
}

type Step = fn(&Left);

const NEEDS: [(&str, Step, Step); 23] = [
    (
        "a branch",
        |left| drop(left.git(&["branch", "x", &left.head])),
        |left| drop(left.git(&["branch", "-D", "x"])),
    ),
    (
        "a packed tag",
        |left| {
            left.git(&["tag", "-a", "-m", "x", "x", &left.head]);
            left.git(&["pack-refs", "--all"]);
        },
        |left| {
            let tag = left.git(&["rev-parse", "x"]);
            left.git(&["tag", "-d", "x"]);
            forget_loose(left, &tag);
        },
    ),
    (
        "a commit on top of it that only a reflog holds",
        |left| {
            let tree = left.git(&["rev-parse", "HEAD^{tree}"]);
            let top = left.git(&["commit-tree", &tree, "-p", &left.head, "-m", "x"]);
            left.git(&["update-ref", "HEAD", &top]);
            left.git(&["update-ref", "HEAD", &left.building.start]);
            let note = left.building.directory.path().join("top");
            fs::write(note, top).unwrap();
        },
        |left| {
            forget_reflogs(left);
            let top = fs::read_to_string(left.building.directory.path().join("top"));
            forget_loose(left, &top.unwrap());
        },
    ),
    (
        "an unreachable commit of the Operator's own",
        |left| {
            let tree = left.git(&["rev-parse", "HEAD^{tree}"]);
            left.git(&["commit-tree", &tree, "-p", &left.head, "-m", "y"]);
        },
        forget_unreachable,
    ),
    (
        "an unreachable tree of the Operator's own",
        |left| {
            let inside = format!("{}:in", left.head);
            left.git(&["read-tree", "--prefix=mine/", &inside]);
            left.git(&["write-tree"]);
            left.git(&["read-tree", "HEAD"]);
        },
        forget_unreachable,
    ),
    (
        "a stash",
        |left| {
            left.git(&["checkout", "--quiet", &left.head, "--", "a"]);
            left.git(&["stash", "--quiet"]);
        },
        |left| {
            left.git(&["stash", "drop", "--quiet"]);
            forget_unreachable(left);
        },
    ),
    (
        "the index",
        |left| {
            let blob = left.git(&["rev-parse", &format!("{}:a", left.head)]);
            let entry = format!("100644,{blob},a");
            left.git(&["update-index", "--add", "--cacheinfo", &entry]);
        },
        |left| drop(left.git(&["read-tree", "HEAD"])),
    ),
    (
        "the HEAD of a worktree whose directory is missing",
        |left| {
            left.git(&["worktree", "add", "--quiet", "--detach", "../x", &left.head]);
            fs::remove_dir_all(left.building.directory.path().join("x")).unwrap();
        },
        |left| drop(left.git(&["worktree", "prune"])),
    ),
    (
        "the index of a worktree whose directory is missing",
        |left| {
            left.git(&["worktree", "add", "--quiet", "--detach", "../x", "HEAD"]);
            let worktree = left.building.directory.path().join("x");
            git(&worktree, &["read-tree", &left.head]);
            fs::remove_dir_all(worktree).unwrap();
        },
        |left| drop(left.git(&["worktree", "prune"])),
    ),
    (
        "the reflog of a worktree",
        |left| {
            left.git(&["worktree", "add", "--quiet", "--detach", "../x", &left.head]);
            let worktree = left.building.directory.path().join("x");
            git(
                &worktree,
                &["reset", "--quiet", "--hard", &left.building.start],
            );
            let own = left.building.checkout().join(".git/worktrees/x");
            fs::remove_file(own.join("ORIG_HEAD")).unwrap();
        },
        |left| drop(left.git(&["worktree", "remove", "x"])),
    ),
    (
        "a ref of a worktree's own",
        |left| {
            left.git(&["worktree", "add", "--quiet", "--detach", "../x", "HEAD"]);
            let worktree = left.building.directory.path().join("x");
            git(&worktree, &["update-ref", "refs/bisect/bad", &left.head]);
        },
        |left| drop(left.git(&["worktree", "remove", "x"])),
    ),
    (
        "a merge that is not finished",
        |left| write(&in_git(left, "MERGE_HEAD"), &format!("{}\n", left.head)),
        |left| fs::remove_file(in_git(left, "MERGE_HEAD")).unwrap(),
    ),
    (
        "a rebase that is being edited, with a short id",
        |left| {
            let line = format!("pick {} Change\n", &left.head[..8]);
            write(&in_git(left, "rebase-merge/git-rebase-todo"), &line);
        },
        |left| fs::remove_dir_all(in_git(left, "rebase-merge")).unwrap(),
    ),
    (
        "where a shallow clone ends",
        |left| write(&in_git(left, "shallow"), &format!("{}\n", left.head)),
        |left| fs::remove_file(in_git(left, "shallow")).unwrap(),
    ),
    (
        "a graft in the place of a parent in it",
        |left| {
            let tree = left.git(&["rev-parse", "HEAD^{tree}"]);
            let top = left.git(&["commit-tree", &tree, "-p", &left.head, "-m", "z"]);
            let graft = format!("{top} {}\n", left.building.start);
            write(&in_git(left, "info/grafts"), &graft);
        },
        |left| {
            fs::remove_file(in_git(left, "info/grafts")).unwrap();
            forget_unreachable(left);
        },
    ),
    (
        "a .keep file",
        |left| write(&left.pack("keep"), ""),
        |left| fs::remove_file(left.pack("keep")).unwrap(),
    ),
    (
        "a multi-pack-index",
        |left| drop(left.git(&["multi-pack-index", "write"])),
        |left| fs::remove_file(left.objects().join("pack/multi-pack-index")).unwrap(),
    ),
    (
        "a commit-graph",
        |left| {
            left.git(&["update-ref", "refs/x", &left.head]);
            left.git(&["commit-graph", "write", "--reachable"]);
            left.git(&["update-ref", "-d", "refs/x"]);
        },
        |left| fs::remove_file(left.objects().join("info/commit-graph")).unwrap(),
    ),
    (
        "a split commit-graph",
        |left| {
            left.git(&["update-ref", "refs/x", &left.head]);
            left.git(&["commit-graph", "write", "--reachable", "--split"]);
            left.git(&["update-ref", "-d", "refs/x"]);
        },
        |left| fs::remove_dir_all(left.objects().join("info/commit-graphs")).unwrap(),
    ),
    (
        "objects that git was told to keep for others",
        |left| {
            left.git(&["config", "core.repositoryFormatVersion", "1"]);
            left.git(&["config", "extensions.preciousObjects", "true"]);
        },
        |left| drop(left.git(&["config", "--unset", "extensions.preciousObjects"])),
    ),
    (
        "an object that is missing",
        |left| {
            let commit = left.building.directory.path().join("commit");
            let who = "Ada <ada@example.com> 1700000000 +0000";
            let tree = "1".repeat(40);
            write(
                &commit,
                &format!("tree {tree}\nauthor {who}\ncommitter {who}\n\nx\n"),
            );
            let commit = commit.to_str().unwrap();
            left.git(&["hash-object", "-t", "commit", "-w", commit]);
        },
        forget_unreachable,
    ),
    (
        "a ref that can't be read",
        |left| {
            left.git(&["branch", "x"]);
            let branch = in_git(left, "refs/heads/x");
            fs::set_permissions(branch, fs::Permissions::from_mode(0o0)).unwrap();
        },
        |left| fs::remove_file(in_git(left, "refs/heads/x")).unwrap(),
    ),
    (
        "a git that is at work",
        |left| write(&in_git(left, "index.lock"), ""),
        |left| fs::remove_file(in_git(left, "index.lock")).unwrap(),
    ),
];

#[tokio::test]
async fn a_pack_stays_while_anything_in_the_checkout_needs_it() {
    let left = Left::ended().await;
    forget_reflogs(&left);
    assert!(left.would_go().await);
    for (need, begin, end) in NEEDS {
        begin(&left);
        assert!(!left.would_go().await, "{need}");
        end(&left);
        assert!(left.would_go().await, "after {need}");
    }
    left.tidies().await;
    assert_eq!(left.packs(), [""; 0]);
    left.is_whole();
}

fn in_git(left: &Left, name: &str) -> PathBuf {
    left.building.checkout().join(".git").join(name)
}

fn forget_reflogs(left: &Left) {
    let expire = [
        "reflog",
        "expire",
        "--expire=now",
        "--expire-unreachable=now",
        "--all",
    ];
    left.git(&expire);
    let _ = fs::remove_file(in_git(left, "ORIG_HEAD"));
}

fn forget_loose(left: &Left, id: &str) {
    let (start, rest) = id.split_at(2);
    fs::remove_file(left.objects().join(start).join(rest)).unwrap();
}

fn forget_unreachable(left: &Left) {
    forget_reflogs(left);
    let reachable = left.git(&["rev-list", "--objects", "--no-object-names", "--all"]);
    for start in 0..=u8::MAX {
        let ids = loose_ids(&left.objects(), &format!("{start:02x}")).unwrap();
        for id in ids.lines().filter(|id| !reachable.contains(id)) {
            forget_loose(left, id);
        }
    }
}

#[tokio::test]
async fn a_checkout_that_borrows_objects_by_a_relative_path_is_looked_through() {
    let left = Left::ended().await;
    let other = left.building.directory.path().join("other");
    git(
        left.building.directory.path(),
        &["init", "--quiet", "other"],
    );
    write(&other.join("theirs"), "theirs\n");
    let theirs = git(&other, &["hash-object", "-w", "theirs"]);
    let borrowed = "../../../other/.git/objects\n";
    write(&left.objects().join("info/alternates"), borrowed);
    left.git(&["update-ref", "refs/theirs", &theirs]);
    assert!(!left.tidies().await);
    assert_eq!(left.packs(), [""; 0]);
    left.is_whole();
}

#[tokio::test]
async fn a_pack_that_is_needed_after_it_was_set_aside_goes_back() {
    let left = Left::ended().await;
    let before = left.packs();
    let branch = in_git(&left, "refs/heads/x");
    let look_again_soon = left.tidies_and(async || write(&branch, &format!("{}\n", left.head)));
    assert!(look_again_soon.await);
    assert_eq!(left.packs(), before);
    left.is_whole();
    left.git(&["branch", "-D", "x"]);

    let too_late = async || left.hands.pass(LONGEST_TIDY);
    assert!(!left.tidies_and(too_late).await);
    assert_eq!(left.packs(), before);
    assert_eq!(left.recorded().await.len(), 1);
    left.is_whole();
    left.tidies().await;
    assert_eq!(left.packs(), [""; 0]);
}

#[tokio::test]
async fn a_move_that_runs_or_ran_meanwhile_puts_the_packs_off() {
    let left = Left::ended().await;
    let fetches = &left.building.coordinator().fetches;
    let running = fetches.begin(99).unwrap();
    assert!(left.tidies().await);
    assert_eq!(left.packs().len(), 1);
    let begun = fetches.begun();
    assert_eq!(fetches.if_none_since(begun, || ()), None);
    drop(running);
    assert_eq!(fetches.if_none_since(begun, || ()), Some(()));
    drop(fetches.begin(99));
    assert_eq!(fetches.if_none_since(begun, || ()), None);
    assert!(!left.tidies().await);
    assert_eq!(left.packs(), [""; 0]);
}

#[tokio::test]
async fn a_move_that_begins_while_packs_are_aside_fetches_what_it_needs_itself() {
    let left = Left::ended().await;
    let building = &left.building;
    let again = async || {
        let task = start(building.coordinator(), building.worker).await;
        assert_eq!(task, building.task);
        building.plans(&["schema"]).await;
        building.implement_first(&left.head).await.unwrap();
    };
    assert!(left.tidies_and(again).await);
    assert_eq!(left.packs().len(), 1);
    assert_eq!(building.refs().len(), 1);
    left.is_whole();
    left.releases().await;
    left.tidies().await;
    assert_eq!(left.packs(), [""; 0]);
    left.is_whole();
}

#[tokio::test]
async fn a_pack_stays_while_another_claim_needs_a_commit_in_it() {
    let left = Left::ended().await;
    let building = &left.building;
    start(building.coordinator(), building.worker).await;
    building.plans(&["schema"]).await;
    building.implement_first(&left.head).await.unwrap();
    assert_eq!(left.recorded().await.len(), 1);
    assert!(!left.would_go().await);
    let hidden = format!("refs/brig/{}/schema", building.task);
    left.git(&["update-ref", "-d", &hidden]);
    assert!(!left.would_go().await);
    left.releases().await;
    assert!(left.would_go().await);
}

#[tokio::test]
async fn a_pack_git_was_asked_to_write_to_again_stays_for_two_weeks() {
    let left = Left::ended().await;
    write(&left.building.checkout().join("a"), "a\n");
    let pack = File::open(left.pack("pack")).unwrap();
    let hour_ago = modified_at(&left.pack("pack")).unwrap() - Duration::from_hours(1);
    let since_1970 = Duration::try_from(hour_ago.as_duration()).unwrap();
    pack.set_modified(SystemTime::UNIX_EPOCH + since_1970)
        .unwrap();
    let sql = "UPDATE fetched_packs SET modified_at_ms = ?1";
    let pool = left.building.coordinator().store.pool();
    let update = sqlx::query(sql).bind(hour_ago.as_millisecond());
    update.execute(pool).await.unwrap();
    assert!(left.would_go().await);
    left.git(&["hash-object", "-w", "a"]);
    assert_eq!(loose_ids(&left.objects(), "78").unwrap(), "");
    assert!(!left.would_go().await);
    left.hands.pass(KEPT_ONCE_TOUCHED + Duration::from_hours(1));
    assert!(left.would_go().await);
}

#[tokio::test]
async fn a_recorded_name_that_is_not_one_is_never_part_of_a_path() {
    let left = Left::ended().await;
    let outside = left.objects().join("pack/x/pack-..");
    write(&outside, "mine\n");
    let pool = left.building.coordinator().store.pool();
    for name in [
        "../info/alternates",
        "x",
        "",
        &"A".repeat(40),
        &"a".repeat(64),
    ] {
        let sql = "INSERT INTO fetched_packs (claim_id, name, modified_at_ms)
                   SELECT claim_id, ?1, 0 FROM fetched_packs LIMIT 1";
        sqlx::query(sql).bind(name).execute(pool).await.unwrap();
    }
    left.tidies().await;
    assert_eq!(left.packs(), [""; 0]);
    assert_eq!(left.recorded().await.len(), 5);
    assert!(outside.exists());
}

#[tokio::test]
async fn a_pack_the_operator_repacked_or_replaced_is_left_alone() {
    let left = Left::ended().await;
    let (pack, index) = (left.pack("pack"), left.pack("idx"));
    let bytes = fs::read(&pack).unwrap();
    fs::set_permissions(&pack, fs::Permissions::from_mode(0o644)).unwrap();
    let modified_at = pack.metadata().unwrap().modified().unwrap();
    let mut others = bytes.clone();
    *others.last_mut().unwrap() ^= 1;
    fs::write(&pack, others).unwrap();
    File::open(&pack)
        .unwrap()
        .set_modified(modified_at)
        .unwrap();
    assert!(!left.would_go().await);
    fs::write(&pack, bytes).unwrap();
    File::open(&pack)
        .unwrap()
        .set_modified(modified_at)
        .unwrap();
    assert!(left.would_go().await);

    left.git(&["branch", "x", &left.head]);
    left.git(&["repack", "--quiet", "-a", "-d"]);
    left.git(&["branch", "-D", "x"]);
    assert!(!pack.exists() && !index.exists());
    let repacked = left.packs();
    assert!(!left.tidies().await);
    assert_eq!(left.packs(), repacked);
    assert_eq!(left.recorded().await, [""; 0]);
}

#[tokio::test]
async fn packs_that_a_crash_left_aside_go_back_at_the_start() {
    let left = Left::ended().await;
    let (pack, index) = (left.pack("pack"), left.pack("idx"));
    for moved in [&[&index][..], &[&index, &pack]] {
        let aside = left.objects().join("brig-checking-0123456789abcdef");
        fs::create_dir_all(aside.join("pack")).unwrap();
        write(&aside.join("info/alternates"), "..\n");
        for file in moved {
            let name = file.file_name().unwrap();
            fs::rename(file, aside.join("pack").join(name)).unwrap();
        }
        left.building
            .coordinator()
            .tidy_up_after_the_last_run()
            .await;
        assert!(pack.exists() && index.exists() && !aside.exists());
        left.git(&["cat-file", "-e", &left.head]);
        left.is_whole();
    }
}

#[tokio::test]
async fn packs_that_a_crash_left_half_deleted_go_at_the_start() {
    let left = Left::ended().await;
    let deleted = left.objects().join("tmp_objdir-brig-0123456789abcdef");
    write(&deleted.join("brig.lock"), "");
    fs::create_dir(deleted.join("pack")).unwrap();
    fs::remove_file(left.pack("rev")).unwrap();
    fs::rename(left.pack("idx"), deleted.join("pack/pack-x.idx")).unwrap();
    fs::remove_file(left.pack("pack")).unwrap();
    let coordinator = left.building.coordinator();
    coordinator.tidy_up_after_the_last_run().await;
    assert!(!deleted.exists());
    assert!(!left.tidies().await);
    assert_eq!(left.recorded().await, [""; 0]);
    left.is_whole();
}

#[tokio::test]
async fn the_packs_go_in_the_background() {
    let left = Left::held().await;
    let coordinator = left.building.coordinator();
    let gone = async {
        left.releases().await;
        assert_eq!(left.packs().len(), 1);
        until(|| left.aside().is_some()).await;
        left.hands.pass(SETTLES_WITHIN);
        until(|| left.packs().is_empty() && left.aside().is_none()).await;
        while !left.recorded().await.is_empty() {
            yield_now().await;
        }
    };
    tokio::select! {
        () = coordinator.tidy_up_worktrees_when_told() => {}
        never = coordinator.tidy_up_packs_when_told() => never,
        () = gone => return,
    }
    panic!("it stopped listening");
}

#[tokio::test]
async fn packs_that_git_may_be_using_are_looked_at_again_soon() {
    let left = Left::ended().await;
    for lock in ["index.lock", "objects/pack/multi-pack-index.lock"] {
        write(&in_git(&left, lock), "");
        assert!(left.tidies().await, "{lock}");
        assert_eq!(left.packs().len(), 1);
        fs::remove_file(in_git(&left, lock)).unwrap();
    }
    assert!(!left.tidies().await);
    assert_eq!(left.packs(), [""; 0]);
}

#[test]
fn ids_are_found_by_their_first_digits() {
    let id = |first: u8| {
        let mut id = [0x5a; ID_BYTES];
        id[0] = first;
        id
    };
    let ids = Ids(vec![id(0x01), id(0x7f), id(0xff)]);
    for digits in ["015a5a5", "7f5a5a5a", "FF5A5A5", &line_of(&id(0xff))[..40]] {
        assert!(ids.hold(digits.as_bytes()), "{digits}");
    }
    for digits in ["015a5a6", "0000000", "fffffff", &"01".repeat(33)] {
        assert!(!ids.hold(digits.as_bytes()), "{digits}");
    }
}

#[test]
fn a_file_that_is_cut_short_or_odd_is_not_read_as_empty() {
    assert!(ids_in(b"").is_none());
    let mut index = INDEX_START.to_vec();
    index.resize(COUNT_AT, 0);
    index.extend([0, 0, 0, 1]);
    assert!(ids_in(&index).is_none());
    index.extend([7; ID_BYTES]);
    assert_eq!(ids_in(&index).unwrap().0, [[7; ID_BYTES]]);

    let table = [
        &b"CGPH\x01\x01\x01\x00"[..],
        b"OIDL\0\0\0\0\0\0\0\x20",
        b"\0\0\0\0\0\0\0\0\0\0\0\x22",
        b"ab",
    ];
    let graph = table.concat();
    assert_eq!(chunk(&graph, b"CGPH", 8, b"OIDL"), Some(&b"ab"[..]));
    assert_eq!(chunk(&graph[..33], b"CGPH", 8, b"OIDL"), None);
    assert_eq!(chunk(&graph, b"MIDX", 8, b"OIDL"), None);
    assert_eq!(chunk(&graph, b"CGPH", 8, b"PNAM"), None);
}
