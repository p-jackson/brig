use std::os::unix::fs::PermissionsExt;
use std::time::SystemTime;

use tokio::task::yield_now;

use brig_domain::WorkerRemoval;

use super::*;
use crate::claims::tests::{cancel, release, start};
use crate::implementing::tests::{Building, git, until};
use crate::{Clock, ClockHands, Door};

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
        left.has_sandboxes(false).await;
        left
    }

    pub async fn has_sandboxes(&self, has: bool) {
        let sql = "UPDATE workers SET removed_at_ms = ?1, name_freed_at_ms = ?1";
        let pool = self.building.coordinator().store.pool();
        let gone_at = (!has).then_some(1);
        sqlx::query(sql).bind(gone_at).execute(pool).await.unwrap();
    }

    async fn has_another_worker_at(&self, checkout: &Path) {
        let made =
            "INSERT INTO workers (name, checkout, token_hash, port, brig_worker_version, kit_hash)
             SELECT 'bob', ?1, zeroblob(32), 1, brig_worker_version, kit_hash FROM workers LIMIT 1";
        let made = sqlx::query(made).bind(checkout.to_str().unwrap());
        let pool = self.building.coordinator().store.pool();
        made.execute(pool).await.unwrap();
    }

    async fn reached(&self) -> usize {
        let coordinator = self.building.coordinator();
        let checkout = self.building.checkout();
        let registered = RegisteredCheckout::at(&coordinator.clock, &checkout);
        let store = registered.object_store().await.unwrap();
        let recorded = coordinator.store.packs_to_tidy().await.unwrap();
        let (candidates, _) = coordinator.candidates(&store, &recorded).await.unwrap();
        assert_eq!(candidates.len(), 1);
        store.reached(&candidates, None).await.unwrap().len()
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

    left.has_sandboxes(false).await;
    assert!(!left.would_go().await);
    left.has_sandboxes(true).await;
    left.releases().await;
    left.has_sandboxes(false).await;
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
    left.has_sandboxes(false).await;
    left.tidies().await;
    assert_eq!(left.packs().len(), 1);
    left.is_whole();
    left.git(&["branch", "--quiet", "-D", "mine"]);
    left.tidies().await;
    assert_eq!(left.packs(), [""; 0]);
    left.is_whole();
}

type Step = fn(&Left);

const NEEDS: [(&str, Step, Step); 39] = [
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
        "a pick that is waiting, with a very short id",
        |left| {
            let line = format!("pick {} y\n", &left.head[..5]);
            write(&in_git(left, "sequencer/todo"), &line);
        },
        |left| fs::remove_dir_all(in_git(left, "sequencer")).unwrap(),
    ),
    (
        "refs that only git can read",
        |left| {
            left.git(&["refs", "migrate", "--ref-format=reftable"]);
            left.git(&["update-ref", "CHERRY_PICK_HEAD", &left.head]);
        },
        |left| {
            left.git(&["update-ref", "-d", "CHERRY_PICK_HEAD"]);
            left.git(&["refs", "migrate", "--ref-format=files"]);
        },
    ),
    (
        "an index that git doesn't know of",
        |left| {
            fs::copy(in_git(left, "index"), in_git(left, "mine.index")).unwrap();
        },
        |left| fs::remove_file(in_git(left, "mine.index")).unwrap(),
    ),
    (
        "a submodule that borrows objects",
        |left| borrows(left, &in_git(left, "modules/a/b")),
        forget_modules,
    ),
    (
        "a submodule named objects that borrows objects",
        |left| borrows(left, &in_git(left, "modules/objects")),
        forget_modules,
    ),
    (
        "a submodule in a directory named objects that borrows objects",
        |left| borrows(left, &in_git(left, "modules/vendor/objects/a")),
        forget_modules,
    ),
    (
        "a submodule behind a link",
        |left| {
            fs::create_dir(in_git(left, "modules")).unwrap();
            let elsewhere = left.building.directory.path();
            std::os::unix::fs::symlink(elsewhere, in_git(left, "modules/a")).unwrap();
        },
        forget_modules,
    ),
    (
        "submodules behind a link that leads nowhere",
        |left| std::os::unix::fs::symlink("nowhere", in_git(left, "modules")).unwrap(),
        |left| fs::remove_file(in_git(left, "modules")).unwrap(),
    ),
    (
        "an older clone that is partial",
        |left| drop(left.git(&["config", "extensions.partialClone", "origin"])),
        |left| drop(left.git(&["config", "--unset", "extensions.partialClone"])),
    ),
    (
        "a clone that is partial",
        |left| drop(left.git(&["config", "remote.a.b.promisor", "true"])),
        |left| drop(left.git(&["config", "--remove-section", "remote.a.b"])),
    ),
    (
        "a pack of a clone that was partial",
        |left| write(&left.objects().join("pack/pack-x.promisor"), ""),
        |left| fs::remove_file(left.objects().join("pack/pack-x.promisor")).unwrap(),
    ),
    (
        "a pack index that can't be read",
        |left| {
            write(&left.objects().join("pack/pack-x.idx"), "odd");
            write(&left.objects().join("pack/pack-x.pack"), "odd");
        },
        |left| {
            fs::remove_file(left.objects().join("pack/pack-x.idx")).unwrap();
            fs::remove_file(left.objects().join("pack/pack-x.pack")).unwrap();
        },
    ),
    (
        "a file that is too large to look through",
        |left| {
            let large = File::create(in_git(left, "large")).unwrap();
            large.set_len(LARGEST_TEXT + 1).unwrap();
        },
        |left| fs::remove_file(in_git(left, "large")).unwrap(),
    ),
    (
        "a link to a directory",
        |left| {
            let empty = left.building.directory.path().join("empty");
            fs::create_dir_all(&empty).unwrap();
            std::os::unix::fs::symlink(empty, in_git(left, "elsewhere")).unwrap();
        },
        |left| fs::remove_file(in_git(left, "elsewhere")).unwrap(),
    ),
    (
        "a file beside it that Brig did not bring",
        |left| write(&left.pack("bitmap"), ""),
        |left| fs::remove_file(left.pack("bitmap")).unwrap(),
    ),
    (
        "a garbage collection that runs",
        |left| write(&in_git(left, "gc.pid"), "1 here\n"),
        |left| fs::remove_file(in_git(left, "gc.pid")).unwrap(),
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

fn borrows(left: &Left, module: &Path) {
    fs::create_dir_all(module).unwrap();
    git(module, &["init", "--quiet", "--bare"]);
    let objects = format!("{}\n", left.objects().display());
    write(&module.join("objects/info/alternates"), &objects);
}

fn forget_modules(left: &Left) {
    fs::remove_dir_all(in_git(left, "modules")).unwrap();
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
        left.has_sandboxes(true).await;
        let task = start(building.coordinator(), building.worker).await;
        assert_eq!(task, building.task);
        building.plans(&["schema"]).await;
        building.implement_first(&left.head).await.unwrap();
        left.has_sandboxes(false).await;
    };
    assert!(left.tidies_and(again).await);
    assert_eq!(left.packs().len(), 1);
    assert_eq!(building.refs().len(), 1);
    left.is_whole();
    left.has_sandboxes(true).await;
    left.releases().await;
    left.has_sandboxes(false).await;
    left.tidies().await;
    assert_eq!(left.packs(), [""; 0]);
    left.is_whole();
}

#[tokio::test]
async fn a_pack_stays_while_another_claim_needs_a_commit_in_it() {
    let left = Left::ended().await;
    let building = &left.building;
    left.has_sandboxes(true).await;
    start(building.coordinator(), building.worker).await;
    building.plans(&["schema"]).await;
    building.implement_first(&left.head).await.unwrap();
    assert_eq!(left.recorded().await.len(), 1);
    left.has_sandboxes(false).await;
    assert!(!left.would_go().await);
    let hidden = format!("refs/brig/{}/schema", building.task);
    left.git(&["update-ref", "-d", &hidden]);
    assert!(!left.would_go().await);
    let commits = building.coordinator().store.commits_of_untidied_claims();
    let commits: BTreeSet<_> = commits.await.unwrap().into_iter().collect();
    let expected = [left.head.clone(), building.start.clone()];
    assert_eq!(commits, BTreeSet::from(expected));
    left.has_sandboxes(true).await;
    left.releases().await;
    left.has_sandboxes(false).await;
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

    let bytes = fs::read(&index).unwrap();
    fs::set_permissions(&index, fs::Permissions::from_mode(0o644)).unwrap();
    let mut others = bytes.clone();
    let of_the_pack = others.len() - 2 * ID_BYTES;
    others[of_the_pack] ^= 1;
    fs::write(&index, others).unwrap();
    assert!(!left.would_go().await);
    fs::write(&index, bytes).unwrap();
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
async fn packs_that_are_aside_go_back_before_the_next_look() {
    let left = Left::ended().await;
    let (pack, index) = (left.pack("pack"), left.pack("idx"));
    let aside = left.objects().join("brig-checking-0123456789abcdef");
    write(&aside.join("brig.lock"), "");
    write(&aside.join("info/alternates"), "..\n");
    fs::create_dir(aside.join("pack")).unwrap();
    for file in [&index, &pack] {
        let name = file.file_name().unwrap();
        fs::rename(file, aside.join("pack").join(name)).unwrap();
    }
    let other = File::open(aside.join("brig.lock")).unwrap();
    other.lock().unwrap();
    put_back_what_is_aside(&left.objects()).unwrap();
    assert!(aside.exists() && !pack.exists());
    other.unlock().unwrap();
    left.has_sandboxes(true).await;
    assert!(!left.building.coordinator().tidy_up_packs().await);
    assert!(!aside.exists() && pack.exists() && index.exists());
    assert_eq!(left.recorded().await.len(), 1);
}

#[tokio::test]
async fn a_pack_goes_back_when_git_used_or_fetched_it_meanwhile() {
    let left = Left::ended().await;
    let before = left.packs();
    let touch = async || {
        let aside = left.aside().unwrap().join("pack");
        let pack = File::open(aside.join(format!("{}.pack", before[0]))).unwrap();
        let modified_at = pack.metadata().unwrap().modified().unwrap();
        pack.set_modified(modified_at + Duration::from_secs(1))
            .unwrap();
    };
    let fetch = async || {
        for file in fs::read_dir(left.aside().unwrap().join("pack")).unwrap() {
            let file = file.unwrap();
            let place = left.objects().join("pack").join(file.file_name());
            fs::copy(file.path(), place).unwrap();
        }
    };
    assert!(left.tidies_and(fetch).await);
    assert_eq!(left.packs(), before);
    assert_eq!(left.recorded().await.len(), 1);
    left.is_whole();
    let sql = "UPDATE fetched_packs SET modified_at_ms = ?1";
    let pool = left.building.coordinator().store.pool();
    let now = modified_at(&left.pack("pack")).unwrap().as_millisecond();
    sqlx::query(sql).bind(now).execute(pool).await.unwrap();
    assert!(left.tidies_and(touch).await);
    assert_eq!(left.packs(), before);
    left.is_whole();
}

#[tokio::test]
async fn the_packs_stay_while_a_sandbox_of_the_checkout_exists() {
    let left = Left::ended().await;
    left.has_sandboxes(true).await;
    assert!(!left.would_go().await);
    let link = left.building.directory.path().join("link");
    std::os::unix::fs::symlink(left.building.checkout(), &link).unwrap();
    let pool = left.building.coordinator().store.pool();
    left.has_another_worker_at(&link).await;
    let freed = "UPDATE workers SET removed_at_ms = 1, name_freed_at_ms = 1 WHERE name = ?1";
    sqlx::query(freed).bind("ada").execute(pool).await.unwrap();
    assert!(!left.would_go().await);
    sqlx::query(freed).bind("bob").execute(pool).await.unwrap();
    assert!(left.would_go().await);
    assert!(
        !left
            .tidies_and(async || left.has_sandboxes(true).await)
            .await
    );
    assert_eq!(left.packs().len(), 1);
    left.is_whole();
}

#[tokio::test]
async fn git_itself_finds_what_a_ref_or_a_reflog_needs() {
    let left = Left::ended().await;
    assert_eq!(left.reached().await, 0);
    left.git(&["update-ref", "refs/x", &left.head]);
    assert_eq!(left.reached().await, 1);
    left.git(&["update-ref", "-d", "refs/x"]);
    assert_eq!(left.reached().await, 0);
    left.git(&["update-ref", "refs/heads/x", &left.head]);
    left.git(&["update-ref", "refs/heads/x", &left.building.start]);
    assert_eq!(left.reached().await, 1);
}

#[tokio::test]
async fn the_pack_of_an_edit_to_a_large_file_holds_nothing_the_checkout_has_and_goes() {
    let (hands, clock) = Clock::set_at(Clock::system().now());
    let building = Building::planning(clock, &["schema"]).await;
    let lines: String = (0..3_000)
        .flat_map(|line| [line.to_string(), "\n".into()])
        .collect();
    let checkout = building.checkout();
    for (name, text) in [("large", &*lines), ("old", "old\n")] {
        write(&checkout.join(name), text);
        git(&checkout, &["add", "."]);
        git(&checkout, &["commit", "--quiet", "--message", name]);
    }
    git(&checkout, &["rm", "--quiet", "old"]);
    git(
        &checkout,
        &["commit", "--quiet", "--message", "Without old"],
    );
    write(&checkout.join("mine"), "mine\n");
    let mine = git(&checkout, &["hash-object", "-w", "mine"]);
    let start = git(&checkout, &["rev-parse", "HEAD"]);
    git(&building.sandbox(), &["pull", "--quiet", "origin", "main"]);
    let edited = format!("{lines}one more\n");
    let head = building.commits(&[("large", &edited), ("old", "old\n"), ("x", "mine\n")]);
    let implemented = building.implement("schema", Some(&start), &head).await;
    implemented.unwrap();
    let left = Left::new(building, head, hands);
    let ids = ids_in_file(&left.pack("idx")).await.unwrap();
    assert_eq!(ids.0.len(), 3);
    left.is_whole();
    left.releases().await;
    left.has_sandboxes(false).await;
    left.git(&["prune-packed"]);
    assert!(!left.tidies().await);
    assert_eq!(left.packs(), [""; 0]);
    left.git(&["cat-file", "-e", &mine]);
    left.is_whole();
}

#[tokio::test]
async fn a_pack_that_may_hold_what_the_checkout_had_is_not_recorded() {
    let building = Building::of(&["schema"]).await;
    let checkout = building.checkout();
    write(&checkout.join("mine"), "mine\n");
    git(&checkout, &["hash-object", "-w", "mine"]);
    git(&checkout, &["config", "pack.window", "odd"]);
    let head = building.commits(&[("a", "a\n"), ("x", "mine\n")]);
    building.implement_first(&head).await.unwrap();
    let (hands, _) = Clock::set_at(Clock::system().now());
    let left = Left::new(building, head, hands);
    assert_eq!(left.packs().len(), 1);
    assert_eq!(left.recorded().await, [""; 0]);
}

async fn with_an_old_copy_of_what_is_fetched() -> (Building, String, PathBuf) {
    let building = Building::of(&["schema"]).await;
    let checkout = building.checkout();
    write(&checkout.join("mine"), "mine\n");
    let mine = git(&checkout, &["hash-object", "-w", "mine"]);
    let objects = checkout.join(".git/objects");
    let loose = objects.join(&mine[..2]).join(&mine[2..]);
    age(&loose);
    (building, mine, loose)
}

fn age(path: &Path) {
    let month = Duration::from_hours(30 * 24);
    let modified_at = path.metadata().unwrap().modified().unwrap();
    let file = File::open(path).unwrap();
    file.set_modified(modified_at - month).unwrap();
}

async fn implements_it_as(building: Building, meanwhile: impl Fn(&Path)) -> Left {
    building.commits(&[("x", "mine\n")]);
    let head = building.commits(&[("x", "other\n")]);
    let objects = building.checkout().join(".git/objects");
    let quarantine = || {
        let entries = fs::read_dir(&objects).unwrap();
        let mut paths = entries.map(|entry| entry.unwrap().path());
        paths.find(|path| path.to_str().unwrap().contains(QUARANTINE) && path.join("new").exists())
    };
    let ((), implemented) = tokio::join!(
        async {
            until(|| quarantine().is_some()).await;
            meanwhile(&quarantine().unwrap());
        },
        building.implement_first(&head)
    );
    implemented.unwrap();
    let (hands, _) = Clock::set_at(Clock::system().now());
    Left::new(building, head, hands)
}

#[tokio::test]
async fn an_old_object_that_a_move_relies_on_outlives_a_prune_meanwhile() {
    let (building, mine, loose) = with_an_old_copy_of_what_is_fetched().await;
    let checkout = building.checkout();
    let prune = |_: &Path| drop(git(&checkout, &["prune", "--expire=2.weeks.ago"]));
    let left = implements_it_as(building, prune).await;
    left.is_whole();
    assert!(loose.exists());
    assert_eq!(left.recorded().await.len(), 1);
    let index = ids_in_file(&left.pack("idx")).await.unwrap();
    assert!(!index.hold(mine.as_bytes()));
}

#[tokio::test]
async fn an_old_pack_that_a_move_relies_on_is_renewed() {
    let (building, mine, loose) = with_an_old_copy_of_what_is_fetched().await;
    let list = building.directory.path().join("list");
    write(&list, &format!("{mine}\n"));
    let packed = format!(
        "alias.x=!git pack-objects -q .git/objects/pack/pack < '{}'",
        list.display()
    );
    let name = git(&building.checkout(), &["-c", &packed, "x"]);
    let packs = building.checkout().join(".git/objects/pack");
    let pack = packs.join(format!("pack-{name}.pack"));
    age(&pack);
    let old = modified_at(&pack).unwrap();
    let old_loose = modified_at(&loose).unwrap();
    let left = implements_it_as(building, |_| {}).await;
    assert!(modified_at(&pack).unwrap() > old + Duration::from_hours(29 * 24));
    assert_eq!(modified_at(&loose).unwrap(), old_loose);
    assert_eq!(left.packs().len(), 2);
    assert_eq!(left.recorded().await.len(), 1);
    left.is_whole();
}

#[tokio::test]
async fn a_move_does_not_rely_on_a_copy_that_it_can_not_protect() {
    for is_borrowed in [false, true] {
        let (building, mine, loose) = with_an_old_copy_of_what_is_fetched().await;
        let (checkout, objects) = (
            building.checkout(),
            building.checkout().join(".git/objects"),
        );
        let theirs = building.directory.path().join("theirs");
        if is_borrowed {
            let place = theirs.join(&mine[..2]);
            fs::create_dir_all(&place).unwrap();
            fs::rename(&loose, place.join(&mine[2..])).unwrap();
            let borrowed = format!("{}\n", theirs.display());
            write(&objects.join("info/alternates"), &borrowed);
        } else {
            git(&checkout, &["repack", "--quiet", "--cruft", "-d"]);
            assert!(!loose.exists());
            assert_eq!(files_in(&objects.join("pack"), "mtimes").unwrap().len(), 1);
        }
        building.commits(&[("x", "mine\n")]);
        let head = building.commits(&[("x", "other\n")]);
        building.implement_first(&head).await.unwrap();
        let (hands, _) = Clock::set_at(Clock::system().now());
        let left = Left::new(building, head, hands);
        assert_eq!(left.recorded().await, [""; 0]);
        if is_borrowed {
            fs::remove_file(objects.join("info/alternates")).unwrap();
            fs::remove_dir_all(theirs).unwrap();
        } else {
            for index in files_in(&objects.join("pack"), "mtimes").unwrap() {
                for extension in ["idx", "pack", "rev", "mtimes"] {
                    fs::remove_file(index.with_extension(extension)).unwrap();
                }
            }
        }
        left.is_whole();
        left.git(&["cat-file", "-e", &mine]);
    }
}

#[tokio::test]
async fn a_claim_is_not_charged_for_a_file_that_git_left_half_written() {
    let (building, _, _) = with_an_old_copy_of_what_is_fetched().await;
    git(&building.checkout(), &["config", "pack.window", "odd"]);
    let half = "x".repeat(100_000);
    let left = implements_it_as(building, |quarantine| {
        write(&quarantine.join("pack/tmp_pack_x"), &half);
    })
    .await;
    assert_eq!(left.recorded().await, [""; 0]);
    let moved_in: u64 = ["pack", "idx", "rev"]
        .iter()
        .map(|extension| left.pack(extension).metadata().unwrap().len())
        .sum();
    let sql = "SELECT fetched_bytes FROM claims";
    let pool = left.building.coordinator().store.pool();
    let charged: i64 = sqlx::query_scalar(sql).fetch_one(pool).await.unwrap();
    assert_eq!(u64::try_from(charged).unwrap(), moved_in);
    left.is_whole();
}

#[tokio::test]
async fn nothing_is_left_out_when_the_fetch_left_too_little_time() {
    for (fetch_took, recorded) in [(57, 1), (58, 0)] {
        let (hands, clock) = Clock::set_at(Clock::system().now());
        let building = Building::planning(clock, &["schema"]).await;
        let head = building.commits(&[("a", "a\n")]);
        building.sandbox_runs(
            "touch \"$HERE/began\"; while [ ! -e \"$HERE/go\" ]; do sleep 0.01; done
            shift; exec git upload-pack \"$SANDBOX\"",
        );
        let here = building.directory.path();
        let ((), implemented) = tokio::join!(
            async {
                until(|| here.join("began").exists()).await;
                hands.pass(Duration::from_secs(fetch_took));
                write(&here.join("go"), "");
            },
            building.implement_first(&head)
        );
        implemented.unwrap();
        let left = Left::new(building, head, hands);
        assert_eq!(left.packs().len(), 1);
        assert_eq!(left.recorded().await.len(), recorded);
        left.is_whole();
    }
}

#[tokio::test]
async fn git_makes_a_partial_clone_that_is_not_looked_through() {
    let building = Building::of(&["schema"]).await;
    let here = building.directory.path();
    git(
        &building.checkout(),
        &["config", "uploadpack.allowFilter", "true"],
    );
    let url = format!("file://{}", building.checkout().display());
    let (whole, partial) = (here.join("whole"), here.join("partial"));
    git(here, &["clone", "--quiet", &url, "whole"]);
    git(
        here,
        &["clone", "--quiet", "--filter=blob:none", &url, "partial"],
    );
    for (clone, may_be) in [(&whole, true), (&partial, false)] {
        let clock = Clock::system();
        let store = RegisteredCheckout::at(&clock, clone).object_store().await;
        assert_eq!(store.unwrap().may_be_looked_through, may_be);
    }
    for pack in files_in(&partial.join(".git/objects/pack"), "promisor").unwrap() {
        fs::remove_file(pack).unwrap();
    }
    let clock = Clock::system();
    let store = RegisteredCheckout::at(&clock, &partial)
        .object_store()
        .await;
    assert!(!store.unwrap().may_be_looked_through);
}

#[tokio::test]
async fn a_worker_whose_checkout_is_missing_keeps_all_packs_and_is_named_once_a_look() {
    let left = Left::ended().await;
    left.has_another_worker_at(Path::new("/nowhere/at/all"))
        .await;
    let log = left.building.directory.path().join("log");
    let logged = tracing_subscriber::fmt()
        .with_ansi(false)
        .with_writer(File::create(&log).unwrap());
    let logs = tracing::subscriber::set_default(logged.finish());
    assert!(!left.building.coordinator().tidy_up_packs().await);
    drop(logs);
    let log = fs::read_to_string(log).unwrap();
    assert_eq!(log.matches("/nowhere/at/all").count(), 1, "{log}");
    assert_eq!(left.packs().len(), 1);
}

#[tokio::test]
async fn other_packs_are_read_whatever_their_index_is() {
    let left = Left::ended().await;
    left.git(&["-c", "pack.indexVersion=1", "repack", "--quiet"]);
    write(&left.objects().join("pack/pack-x.idx"), "without a pack");
    assert!(left.would_go().await);
    let tree = left.git(&["rev-parse", "HEAD^{tree}"]);
    let top = left.git(&["commit-tree", &tree, "-p", &left.head, "-m", "x"]);
    let list = left.building.directory.path().join("list");
    write(&list, &format!("{top}\n"));
    let packed = format!(
        "git pack-objects -q --index-version=1 .git/objects/pack/pack < '{}' && git prune-packed",
        list.display()
    );
    left.git(&["-c", &format!("alias.x=!{packed}"), "x"]);
    assert!(!left.objects().join(&top[..2]).join(&top[2..]).exists());
    assert_eq!(left.reached().await, 1);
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
        let removal = WorkerRemoval {
            name: "ada".parse().unwrap(),
            id: None,
            is_forced: false,
        };
        let removed = coordinator.remove_worker(removal, Door::Socket);
        let id = removed.await.unwrap().id;
        coordinator.free_worker_name(id).await.unwrap();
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
