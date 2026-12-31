use std::collections::BTreeMap;
use std::error::Error;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

use brig_domain::{ChangeKey, CommitId, TaskId, TaskState};
use jiff::Timestamp;
use tokio::sync::{self, OwnedMutexGuard};

use crate::git::GitError;
use crate::review_worktree::{ReviewWorktree, WorktreeError};
use crate::store::{StoredWorktree, ToReview};
use crate::workers::to_its_end;
use crate::{Coordinator, StoreError, Unknown};

/// A Task's work, laid out in a worktree for the Operator to read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Review {
    /// Where the worktree is.
    pub path: PathBuf,
    /// The commit that Brig last put the worktree at.
    pub commit: CommitId,
    /// Whether the worktree holds changes of the Operator's, and so was left as it is.
    pub is_edited: bool,
    /// Every implemented Change of the Task, lowest first, with its newest commits.
    pub changes: Vec<ReviewedChange>,
}

/// The commits of one Change. The diff between them is that Change alone.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReviewedChange {
    /// Its key.
    pub key: ChangeKey,
    /// The commit it starts from.
    pub base: CommitId,
    /// Its newest commit.
    pub head: CommitId,
}

/// Something of an ended Task that is kept because deleting it could lose work.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Leftover {
    /// Its id.
    pub id: i64,
    /// The Task it is of.
    pub task: TaskId,
    /// When it was kept.
    pub kept_at: Timestamp,
    /// Where it is.
    pub path: PathBuf,
}

/// Why a Task was not laid out for the Operator to read.
#[derive(Debug, thiserror::Error)]
pub enum OpenReviewError {
    /// It named something that does not exist.
    #[error(transparent)]
    Unknown(#[from] Unknown),
    /// The Task has ended, and what was kept of its commits is gone.
    #[error("Task {task} is {}, so its commits are no longer kept for review", state.as_str())]
    TaskEnded {
        /// The Task.
        task: TaskId,
        /// How it ended.
        state: TaskState,
    },
    /// The Task has no commits to read.
    #[error("Task {0} has no implemented Change, so there is nothing to review")]
    NothingImplemented(TaskId),
    /// Something that Brig did not make is where the worktree goes.
    #[error("{} is in the way, and Brig did not make it: move it first", .0.display())]
    InTheWay(PathBuf),
    /// The commit would fill the disk.
    #[error("the head of Task {0} holds too much to check out")]
    TooLarge(TaskId),
    /// Git or the file system failed.
    #[error("could not make the review worktree of Task {task}")]
    Failed {
        /// The Task.
        task: TaskId,
        /// What the attempt ended in.
        source: Box<dyn Error + Send + Sync>,
    },
    /// The database failed.
    #[error(transparent)]
    Store(#[from] StoreError),
}

/// Why a Leftover was not deleted.
#[derive(Debug, thiserror::Error)]
pub enum DeleteLeftoverError {
    /// It named something that does not exist.
    #[error(transparent)]
    Unknown(#[from] Unknown),
    /// The Operator told git to keep the worktree.
    #[error("{} is locked: run `git worktree unlock` on it first", .0.display())]
    Locked(PathBuf),
    /// The file system failed.
    #[error("could not delete {}", path.display())]
    Failed {
        /// Where the Leftover is.
        path: PathBuf,
        /// What the attempt ended in.
        source: io::Error,
    },
    /// The database failed.
    #[error(transparent)]
    Store(#[from] StoreError),
}

enum Found {
    Nothing,
    AsItWasLeft,
    Edited(CommitId),
}

#[derive(Default)]
pub struct Reviewing(Mutex<BTreeMap<TaskId, Arc<sync::Mutex<()>>>>);

impl Reviewing {
    fn of(&self, task: TaskId) -> Arc<sync::Mutex<()>> {
        let mut tasks = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        Arc::clone(tasks.entry(task).or_default())
    }

    async fn alone(&self, task: TaskId) -> OwnedMutexGuard<()> {
        self.of(task).lock_owned().await
    }

    fn alone_at_once(&self, task: TaskId) -> Option<OwnedMutexGuard<()>> {
        self.of(task).try_lock_owned().ok()
    }
}

impl Coordinator {
    /// Makes a worktree at the newest commits of a Task that a Worker holds, or moves the one there
    /// is, unless the Operator edited it.
    ///
    /// Once begun this runs to its end, also when the caller stops waiting for it.
    pub async fn open_review(self: &Arc<Self>, task: TaskId) -> Result<Review, OpenReviewError> {
        let coordinator = Arc::clone(self);
        to_its_end(async move {
            let alone = coordinator.reviewing.alone(task).await;
            let review = coordinator.lay_out(task).await;
            drop(alone);
            coordinator.tidy_up_worktrees(Some(task)).await;
            let review = review?;
            coordinator.store.to_review(task).await?;
            Ok(review)
        })
        .await
    }

    /// Everything that is kept of ended Tasks, oldest first.
    pub async fn leftovers(&self) -> Result<Vec<Leftover>, StoreError> {
        let leftovers = self.store.leftovers().await?.into_iter();
        Ok(leftovers
            .map(|leftover| Leftover {
                id: leftover.id,
                task: leftover.task,
                kept_at: leftover.kept_at,
                path: self.path_of_review(leftover.task),
            })
            .collect())
    }

    /// Deletes a Leftover, with whatever the Operator changed in it.
    ///
    /// Once begun this runs to its end, also when the caller stops waiting for it.
    pub async fn delete_leftover(self: &Arc<Self>, id: i64) -> Result<(), DeleteLeftoverError> {
        let coordinator = Arc::clone(self);
        to_its_end(async move { coordinator.delete(id).await }).await
    }

    fn path_of_review(&self, task: TaskId) -> PathBuf {
        let all = fs::canonicalize(&self.review_worktrees);
        let all = all.unwrap_or_else(|_| self.review_worktrees.clone());
        all.join(task.to_string())
    }

    fn worktree_at<'a>(&'a self, checkout: &'a Path, path: &'a Path) -> ReviewWorktree<'a> {
        ReviewWorktree {
            clock: &self.clock,
            checkout,
            path,
        }
    }

    async fn lay_out(&self, task: TaskId) -> Result<Review, OpenReviewError> {
        let wanted = self.store.to_review(task).await?;
        let failed = |error| could_not_make(task, error);
        fs::create_dir_all(&self.review_worktrees).map_err(|error| failed(error.into()))?;
        let path = self.path_of_review(task);
        let worktree = self.worktree_at(&wanted.checkout, &path);
        let mut is_kept = false;
        if let Some(before) = self.store.review_worktree_of(task).await? {
            let found = self.look_at(&before, &wanted, &path).await;
            match found.map_err(|error| failed(error.into()))? {
                Found::Edited(commit) => {
                    return Ok(Review {
                        commit,
                        is_edited: true,
                        changes: wanted.changes,
                        path,
                    });
                }
                Found::AsItWasLeft => is_kept = true,
                Found::Nothing => {
                    let at = self.clock.now();
                    self.store.record_deleted_worktree(before.id, at).await?;
                }
            }
        }
        if !is_kept && worktree.is_there() {
            return Err(OpenReviewError::InTheWay(path));
        }
        let at = self.clock.now();
        let id = self.store.begin_review_worktree(task, &wanted, at).await?;
        if is_kept {
            worktree.move_to(&wanted.head).await.map_err(failed)?;
        } else if let Err(error) = worktree.make(&wanted.head).await {
            if worktree.is_there() {
                let deleted = worktree.delete().await;
                deleted.map_err(|error| failed(error.into()))?;
            }
            let at = self.clock.now();
            self.store.record_deleted_worktree(id, at).await?;
            return Err(failed(error));
        }
        let at = self.clock.now();
        let finished = self.store.finish_review_worktree(id, wanted.claim, at);
        finished.await?;
        Ok(Review {
            commit: wanted.head,
            is_edited: false,
            changes: wanted.changes,
            path,
        })
    }

    async fn look_at(
        &self,
        before: &StoredWorktree,
        wanted: &ToReview,
        path: &Path,
    ) -> Result<Found, GitError> {
        let worktree = self.worktree_at(&before.checkout, path);
        if !worktree.is_there() {
            worktree.forget_unless_moved_on(&before.commits()).await?;
            return Ok(Found::Nothing);
        }
        if let Some(commit) = &before.head {
            if worktree.is_edited(&before.commits()).await? {
                return Ok(Found::Edited(commit.clone()));
            }
            if before.checkout == wanted.checkout {
                return Ok(Found::AsItWasLeft);
            }
        }
        worktree.delete().await?;
        Ok(Found::Nothing)
    }

    async fn delete(&self, id: i64) -> Result<(), DeleteLeftoverError> {
        let find = async || {
            let leftovers = self.store.leftovers().await?.into_iter();
            let mut wanted = leftovers.filter(|leftover| leftover.id == id);
            let found = wanted.next().ok_or(Unknown::Leftover(id))?;
            Ok::<_, DeleteLeftoverError>(found.task)
        };
        let task = find().await?;
        let _alone = self.reviewing.alone(task).await;
        find().await?;
        let stored = self.store.review_worktree_of(task).await?;
        let stored = stored.ok_or(Unknown::Leftover(id))?;
        let path = self.path_of_review(task);
        let worktree = self.worktree_at(&stored.checkout, &path);
        if worktree.is_there() {
            if worktree.is_locked().await.unwrap_or_default() {
                return Err(DeleteLeftoverError::Locked(path));
            }
            if let Err(source) = worktree.delete().await {
                return Err(DeleteLeftoverError::Failed { path, source });
            }
        }
        let at = self.clock.now();
        self.store.record_deleted_worktree(stored.id, at).await?;
        Ok(())
    }

    pub(crate) async fn tidy_up_worktrees(&self, task: Option<TaskId>) {
        let tasks = match self.store.tasks_with_worktrees_to_tidy(task).await {
            Ok(tasks) => tasks,
            Err(error) => {
                let error: &dyn Error = &error;
                tracing::warn!(error, "could not find the review worktrees of ended Tasks");
                return;
            }
        };
        for task in tasks {
            let Some(_alone) = self.reviewing.alone_at_once(task) else {
                continue;
            };
            if let Err(error) = self.tidy_up_worktree(task).await {
                let error: &dyn Error = &error;
                tracing::warn!(%task, error, "could not tidy up a review worktree");
            }
        }
    }

    async fn tidy_up_worktree(&self, task: TaskId) -> Result<(), StoreError> {
        let stored = self.store.review_worktree_of(task).await?;
        let Some(left) = stored.filter(|stored| stored.is_over) else {
            return Ok(());
        };
        let path = self.path_of_review(task);
        let worktree = self.worktree_at(&left.checkout, &path);
        let at = self.clock.now();
        if !worktree.is_there() {
            let forgotten = worktree.forget_unless_moved_on(&left.commits()).await;
            if let Err(error) = forgotten {
                let path = path.display();
                tracing::warn!(%path, %error, "git still lists a review worktree that is gone");
            }
            return self.store.record_deleted_worktree(left.id, at).await;
        }
        if left.is_leftover {
            return Ok(());
        }
        let deleted = async {
            let was_told_of = left.head.is_some();
            if was_told_of && worktree.is_edited(&left.commits()).await? {
                return Ok(false);
            }
            worktree.delete().await?;
            Ok::<_, GitError>(true)
        };
        match deleted.await {
            Ok(true) => self.store.record_deleted_worktree(left.id, at).await,
            Ok(false) => self.store.keep_as_leftover(left.id, at).await,
            Err(error) => {
                let path = path.display();
                tracing::warn!(%path, %error, "kept a review worktree that could not be deleted");
                self.store.keep_as_leftover(left.id, at).await
            }
        }
    }
}

fn could_not_make(task: TaskId, error: WorktreeError) -> OpenReviewError {
    match error {
        WorktreeError::TooLarge => OpenReviewError::TooLarge(task),
        WorktreeError::Git(source) => OpenReviewError::Failed {
            task,
            source: source.into(),
        },
    }
}

#[cfg(test)]
mod tests {
    use std::fmt::Write;
    use std::fs::Permissions;
    use std::os::unix::fs::{PermissionsExt, symlink};
    use std::process::Command;

    use brig_domain::WorkerRemoval;
    use brig_proto::host::RemoveWorkerRequest;

    use super::*;
    use crate::claims::tests::{cancel, release, start};
    use crate::implementing::tests::{Building, git};
    use crate::{Door, checkout};

    impl Building {
        async fn review_worktree(&self) -> Result<Review, OpenReviewError> {
            let coordinator = &self.served.coordinator;
            coordinator.open_review(TaskId(self.task)).await
        }

        async fn is_laid_out(&self) -> PathBuf {
            let review = self.review_worktree().await.unwrap();
            assert!(!review.is_edited);
            assert_eq!(head_of(&review.path), review.commit.as_str());
            review.path
        }

        async fn builds_first(&self, files: &[(&str, &str)]) -> String {
            let head = self.commits(files);
            self.implement_first(&head).await.unwrap();
            head
        }

        fn worktrees(&self) -> usize {
            let listed = git(&self.checkout(), &["worktree", "list"]);
            listed.lines().count() - 1
        }

        async fn leftovers(&self) -> Vec<Leftover> {
            self.coordinator().leftovers().await.unwrap()
        }
    }

    fn head_of(worktree: &Path) -> String {
        git(worktree, &["rev-parse", "HEAD"])
    }

    fn read(worktree: &Path, file: &str) -> String {
        fs::read_to_string(worktree.join(file)).unwrap()
    }

    fn held_in(directory: &Path) -> usize {
        fs::read_dir(directory).unwrap().count()
    }

    #[tokio::test]
    async fn a_task_is_laid_out_at_its_topmost_built_change() {
        let building = Building::of(&["schema", "api", "web"]).await;
        let refused = building.review_worktree().await;
        let nothing = OpenReviewError::NothingImplemented(TaskId(building.task));
        assert_eq!(refused.unwrap_err().to_string(), nothing.to_string());
        let schema = building.builds_first(&[("a", "1\n")]).await;
        let api = building.commits(&[("b", "1\n")]);
        building.implement("api", None, &api).await.unwrap();

        let review = building.review_worktree().await.unwrap();
        assert!(!review.is_edited);
        assert_eq!(review.commit.as_str(), api);
        let kept_in = fs::canonicalize(&building.coordinator().review_worktrees);
        let expected = kept_in.unwrap().join(building.task.to_string());
        assert_eq!(review.path, expected);
        let changes: Vec<_> = review
            .changes
            .iter()
            .map(|change| {
                (
                    change.key.as_str(),
                    change.base.as_str(),
                    change.head.as_str(),
                )
            })
            .collect();
        let expected = [
            ("schema", &*building.start, &*schema),
            ("api", &schema, &api),
        ];
        assert_eq!(changes, expected);

        let path = &review.path;
        assert_eq!(head_of(path), api);
        assert_eq!(git(path, &["branch", "--show-current"]), "");
        assert_eq!(
            (read(path, "a"), read(path, "b")),
            ("1\n".into(), "1\n".into())
        );
        let range = format!("{schema}..{api}");
        assert_eq!(git(path, &["diff", "--name-only", &range]), "b");
        let hidden = format!("refs/brig/{}/schema", building.task);
        assert_eq!(git(path, &["rev-parse", &hidden]), schema);
        assert_eq!(git(path, &["status", "--porcelain", "--ignored"]), "");
        checkout::check(&building.checkout()).await.unwrap();
        assert_eq!(building.leftovers().await, []);
    }

    #[tokio::test]
    async fn opening_it_again_moves_it_to_the_newest_commits() {
        let building = Building::of(&["schema"]).await;
        let deep = [("a", "1\n"), ("d/e/f", "1\n")];
        building.builds_first(&deep).await;
        let path = building.is_laid_out().await;
        assert_eq!(building.is_laid_out().await, path);
        fs::remove_dir_all(building.sandbox().join("d")).unwrap();
        let head = building.builds_first(&[("a", "2\n"), ("g", "2\n")]).await;
        assert_eq!(building.is_laid_out().await, path);
        assert_eq!(head_of(&path), head);
        assert_eq!(read(&path, "a"), "2\n");
        assert!(!path.join("d").exists());
        assert_eq!(building.worktrees(), 1);

        fs::remove_dir_all(&path).unwrap();
        assert_eq!(building.is_laid_out().await, path);
        git(
            &building.checkout(),
            &["worktree", "remove", path.to_str().unwrap()],
        );
        assert_eq!(building.is_laid_out().await, path);
        assert_eq!(building.worktrees(), 1);
    }

    #[tokio::test]
    async fn a_worktree_the_operator_edited_is_left_alone() {
        let building = Building::of(&["schema"]).await;
        let ignores = [(".gitignore", "*.log\n"), ("a", "1\n"), ("d/b", "1\n")];
        building.builds_first(&ignores).await;
        let edits: [fn(&Path); 12] = [
            |path| fs::write(path.join("a"), "mine\n").unwrap(),
            |path| fs::remove_file(path.join("a")).unwrap(),
            |path| fs::write(path.join("d/new"), "").unwrap(),
            |path| fs::write(path.join("notes.log"), "").unwrap(),
            |path| {
                fs::write(path.join("a"), "mine\n").unwrap();
                git(path, &["commit", "--quiet", "--all", "--message", "Mine"]);
            },
            |path| drop(git(path, &["switch", "--quiet", "--create", "mine"])),
            |path| drop(git(path, &["rm", "--quiet", "--cached", "a"])),
            |path| {
                git(path, &["update-index", "--assume-unchanged", "a"]);
                fs::write(path.join("a"), "mine\n").unwrap();
            },
            |path| drop(git(&path.join("d"), &["init", "--quiet"])),
            |path| drop(git(path, &["worktree", "lock", path.to_str().unwrap()])),
            |path| fs::set_permissions(path.join("a"), Permissions::from_mode(0o755)).unwrap(),
            |path| fs::remove_file(path.join(".git")).unwrap(),
        ];
        for (number, edit) in edits.into_iter().enumerate() {
            let path = building.is_laid_out().await;
            let before = head_of(&path);
            edit(&path);
            let newest = building.builds_first(&[("c", &number.to_string())]).await;
            let review = building.review_worktree().await.unwrap();
            assert!(review.is_edited, "{number}");
            assert_eq!(review.commit.as_str(), before);
            assert_eq!(review.changes[0].head.as_str(), newest);
            assert_ne!(
                fs::read_to_string(path.join("c")).ok(),
                Some(number.to_string())
            );
            let checkout = building.checkout();
            if number == 9 {
                git(&checkout, &["worktree", "unlock", path.to_str().unwrap()]);
                assert_eq!(building.is_laid_out().await, path);
                continue;
            }
            git(&checkout, &["worktree", "prune"]);
            fs::remove_dir_all(&path).unwrap();
            git(&checkout, &["worktree", "prune"]);
        }
    }

    #[tokio::test]
    async fn commits_made_in_a_worktree_that_was_moved_away_are_not_lost() {
        let building = Building::of(&["schema"]).await;
        building.builds_first(&[("a", "1\n")]).await;
        let path = building.is_laid_out().await;
        fs::write(path.join("a"), "mine\n").unwrap();
        git(&path, &["commit", "--quiet", "--all", "--message", "Mine"]);
        let mine = head_of(&path);
        let away = building.directory.path().join("away");
        fs::rename(&path, &away).unwrap();
        let refused = building.review_worktree().await;
        assert!(matches!(refused, Err(OpenReviewError::Failed { .. })));
        assert_eq!(head_of(&away), mine);
        git(
            &building.checkout(),
            &["worktree", "repair", away.to_str().unwrap()],
        );
        building.is_laid_out().await;
        cancel(building.coordinator(), building.task).await.unwrap();
        assert_eq!(head_of(&away), mine);
        assert!(!path.exists());
    }

    #[tokio::test]
    async fn a_worktree_goes_when_its_task_ends() {
        let building = Building::of(&["schema"]).await;
        let (coordinator, checkout) = (building.coordinator(), building.checkout());
        let other = building.directory.path().join(building.task.to_string());
        let add = ["worktree", "add", "--quiet", "--detach"];
        git(&checkout, &[&add[..], &[other.to_str().unwrap()]].concat());
        building.builds_first(&[("a", "1\n")]).await;
        let path = building.is_laid_out().await;
        assert_eq!(building.worktrees(), 2);
        release(coordinator, building.task).await.unwrap();
        assert!(!path.exists());
        assert_eq!((building.worktrees(), building.refs()), (1, vec![]));
        assert_eq!(held_in(&coordinator.review_worktrees), 0);
        assert_eq!(head_of(&other), building.start);
        let refused = building.review_worktree().await;
        assert!(matches!(
            refused,
            Err(OpenReviewError::NothingImplemented(_))
        ));

        assert_eq!(start(coordinator, building.worker).await, building.task);
        building.plans(&["schema"]).await;
        building.builds_first(&[("a", "2\n")]).await;
        assert_eq!(building.is_laid_out().await, path);
        let request = RemoveWorkerRequest {
            name: "ada".into(),
            is_forced: true,
            ..Default::default()
        };
        let removal = WorkerRemoval::try_from(request).unwrap();
        let coordinator = &building.served.coordinator;
        let removed = coordinator.remove_worker(removal, Door::Socket).await;
        removed.unwrap();
        assert!(!path.exists());
        cancel(coordinator, building.task).await.unwrap();
        let refused = building.review_worktree().await;
        assert!(matches!(refused, Err(OpenReviewError::TaskEnded { .. })));
        let refused = coordinator.open_review(TaskId(9)).await;
        assert!(matches!(refused, Err(OpenReviewError::Unknown(_))));
        assert_eq!(building.leftovers().await, []);
        assert_eq!(building.worktrees(), 1);
    }

    #[tokio::test]
    async fn an_edited_worktree_outlives_its_task_until_it_is_deleted() {
        let building = Building::of(&["schema"]).await;
        building.builds_first(&[("a", "1\n")]).await;
        let path = building.is_laid_out().await;
        let (notes, task) = (path.join("notes"), building.task);
        fs::write(&notes, "Mine\n").unwrap();
        release(building.coordinator(), task).await.unwrap();
        assert_eq!(building.refs(), [""; 0]);
        let kept = building.leftovers().await;
        assert_eq!(kept.len(), 1);
        assert_eq!((kept[0].task, &kept[0].path), (TaskId(task), &path));

        let building = Building {
            served: building.served.restart(async || {}).await,
            ..building
        };
        building.coordinator().tidy_up_after_the_last_run().await;
        assert_eq!(building.leftovers().await, kept);
        assert_eq!(start(building.coordinator(), building.worker).await, task);
        building.plans(&["schema"]).await;
        building.builds_first(&[("a", "2\n")]).await;
        assert!(building.review_worktree().await.unwrap().is_edited);
        assert_eq!(building.leftovers().await, kept);
        fs::remove_file(&notes).unwrap();
        building.is_laid_out().await;
        assert_eq!(building.leftovers().await, []);

        fs::write(&notes, "Mine\n").unwrap();
        cancel(building.coordinator(), task).await.unwrap();
        let again = building.leftovers().await[0].id;
        assert_ne!(again, kept[0].id);
        let coordinator = &building.served.coordinator;
        let refused = coordinator.delete_leftover(kept[0].id).await;
        assert!(matches!(refused, Err(DeleteLeftoverError::Unknown(_))));
        let named = path.to_str().unwrap();
        git(&building.checkout(), &["worktree", "lock", named]);
        let refused = coordinator.delete_leftover(again).await;
        assert!(matches!(refused, Err(DeleteLeftoverError::Locked(_))));
        assert!(notes.exists());
        git(&building.checkout(), &["worktree", "unlock", named]);
        coordinator.delete_leftover(again).await.unwrap();
        assert_eq!(held_in(&coordinator.review_worktrees), 0);
        assert_eq!(building.leftovers().await, []);
        assert_eq!(building.worktrees(), 0);
        let refused = coordinator.delete_leftover(again).await;
        assert!(matches!(refused, Err(DeleteLeftoverError::Unknown(_))));
    }

    #[tokio::test]
    async fn a_worktree_whose_checkout_is_away_is_a_leftover_that_can_be_deleted() {
        let building = Building::of(&["schema"]).await;
        building.builds_first(&[("a", "1\n")]).await;
        let path = building.is_laid_out().await;
        let away = building.directory.path().join("away");
        fs::rename(building.checkout(), &away).unwrap();
        cancel(building.coordinator(), building.task).await.unwrap();
        assert!(path.exists());
        let kept = building.leftovers().await[0].id;
        let coordinator = &building.served.coordinator;
        coordinator.delete_leftover(kept).await.unwrap();
        assert!(!path.exists());
    }

    #[tokio::test]
    async fn a_leftover_deleted_by_hand_is_gone_after_a_restart() {
        let building = Building::of(&["schema"]).await;
        building.builds_first(&[("a", "1\n")]).await;
        let path = building.is_laid_out().await;
        fs::write(path.join("a"), "mine\n").unwrap();
        cancel(building.coordinator(), building.task).await.unwrap();
        assert_eq!(building.leftovers().await.len(), 1);
        fs::remove_dir_all(&path).unwrap();
        building.coordinator().tidy_up_after_the_last_run().await;
        assert_eq!(building.leftovers().await, []);
        assert_eq!(building.worktrees(), 0);
    }

    #[tokio::test]
    async fn what_brig_did_not_make_is_not_touched() {
        let building = Building::of(&["schema"]).await;
        building.builds_first(&[("a", "1\n")]).await;
        let kept_in = &building.coordinator().review_worktrees;
        let path = kept_in.join(building.task.to_string());
        fs::create_dir_all(&path).unwrap();
        fs::write(path.join("notes"), "Mine\n").unwrap();
        let refused = building.review_worktree().await;
        assert!(matches!(refused, Err(OpenReviewError::InTheWay(_))));
        cancel(building.coordinator(), building.task).await.unwrap();
        building.coordinator().tidy_up_after_the_last_run().await;
        assert_eq!(read(&path, "notes"), "Mine\n");
    }

    #[tokio::test]
    async fn what_an_interruption_left_is_finished_or_replaced() {
        let building = Building::of(&["schema"]).await;
        building.builds_first(&[("a", "1\n")]).await;
        let path = building.is_laid_out().await;
        let pool = building.coordinator().store.pool();
        let moved = building.builds_first(&[("a", "2\n")]).await;
        sqlx::query("UPDATE review_worktrees SET next_head = ?1")
            .bind(&moved)
            .execute(pool)
            .await
            .unwrap();
        git(&path, &["checkout", "--quiet", &moved]);
        building.is_laid_out().await;

        let unfinished = "UPDATE review_worktrees SET next_head = head, head = NULL";
        sqlx::query(unfinished).execute(pool).await.unwrap();
        fs::remove_file(path.join("a")).unwrap();
        building.is_laid_out().await;
        assert_eq!(read(&path, "a"), "2\n");

        let kept_in = &building.coordinator().review_worktrees;
        fs::create_dir(kept_in.join(".deleted-0123456789abcdef")).unwrap();
        sqlx::query(unfinished).execute(pool).await.unwrap();
        fs::remove_file(path.join("a")).unwrap();
        cancel(building.coordinator(), building.task).await.unwrap();
        building.coordinator().tidy_up_after_the_last_run().await;
        assert_eq!(held_in(kept_in), 0);
        assert_eq!(building.leftovers().await, []);
        assert_eq!(building.worktrees(), 0);
    }

    #[tokio::test]
    async fn nothing_in_a_commit_makes_git_run_a_program_when_it_is_laid_out() {
        let building = Building::of(&["schema"]).await;
        let (checkout, ran) = (building.checkout(), building.directory.path().join("ran"));
        let touch = format!("touch {}; cat", ran.display());
        let script = format!("#!/bin/sh\n{touch}\n");
        let hooks = checkout.join(".git/hooks");
        fs::create_dir_all(&hooks).unwrap();
        let events = [
            "post-checkout",
            "post-index-change",
            "reference-transaction",
        ];
        for event in events {
            let hook = hooks.join(event);
            fs::write(&hook, &script).unwrap();
            fs::set_permissions(&hook, Permissions::from_mode(0o755)).unwrap();
        }
        for (name, value) in [
            ("hook.shown.event", "post-checkout"),
            ("hook.shown.command", &*touch),
            ("filter.a=b.c.smudge", &touch),
            ("filter.a=b.c.clean", &touch),
            ("filter.long.process", &touch),
            ("filter.long.required", "true"),
            ("core.fsmonitor", &touch),
            ("submodule.recurse", "true"),
            ("core.ignoreStat", "true"),
        ] {
            git(&checkout, &["config", name, value]);
        }
        let info = checkout.join(".git/info");
        fs::create_dir_all(&info).unwrap();
        fs::write(info.join("attributes"), "a filter=a=b.c\nb filter=long\n").unwrap();
        let sandbox = building.sandbox();
        let modules = "[submodule \"lib\"]\n\tpath = lib\n\turl = ../nowhere\n\tupdate = none\n";
        let files = [
            (".gitattributes", "* filter=long text=auto eol=crlf ident\n"),
            (".gitmodules", modules),
            (".git-hooks/post-checkout", &script),
            ("a", "a $Id$\r\nb\n"),
            ("b", "b\n"),
        ];
        for (name, text) in files {
            let file = sandbox.join(name);
            fs::create_dir_all(file.parent().unwrap()).unwrap();
            fs::write(file, text).unwrap();
        }
        let raw = |file: &str| {
            let blob = git(&sandbox, &["hash-object", "-w", "--no-filters", file]);
            git(
                &sandbox,
                &[
                    "update-index",
                    "--add",
                    "--cacheinfo",
                    &format!("100755,{blob},{file}"),
                ],
            );
        };
        for (name, _) in files {
            raw(name);
        }
        let library = format!("160000,{},lib", building.start);
        git(
            &sandbox,
            &["update-index", "--add", "--cacheinfo", &library],
        );
        git(&sandbox, &["commit", "--quiet", "--message", "Change"]);
        let first = git(&sandbox, &["rev-parse", "HEAD"]);
        building.implement_first(&first).await.unwrap();
        git(&checkout, &["config", "core.hooksPath", ".git-hooks"]);
        let path = building.is_laid_out().await;
        assert_eq!(read(&path, "a"), "a $Id$\r\nb\n");
        assert_eq!(held_in(&path.join("lib")), 0);

        fs::write(sandbox.join("b"), "c\n").unwrap();
        raw("b");
        git(&sandbox, &["commit", "--quiet", "--message", "Change"]);
        let second = git(&sandbox, &["rev-parse", "HEAD"]);
        building.implement_first(&second).await.unwrap();
        building.is_laid_out().await;
        assert_eq!(read(&path, "b"), "c\n");
        cancel(building.coordinator(), building.task).await.unwrap();
        assert!(!path.exists());
        assert_eq!(building.leftovers().await, []);
        assert!(!ran.exists());
    }

    #[tokio::test]
    async fn a_link_out_of_the_worktree_is_never_followed() {
        let building = Building::of(&["schema"]).await;
        let (sandbox, outside) = (
            building.sandbox(),
            building.directory.path().join("outside"),
        );
        fs::create_dir(&outside).unwrap();
        fs::write(outside.join("f"), "Mine\n").unwrap();
        building.builds_first(&[("d/f", "1\n")]).await;
        let path = building.is_laid_out().await;
        fs::remove_dir_all(sandbox.join("d")).unwrap();
        symlink(&outside, sandbox.join("d")).unwrap();
        building.builds_first(&[]).await;
        building.is_laid_out().await;
        assert_eq!(fs::read_link(path.join("d")).unwrap(), outside);
        fs::remove_file(sandbox.join("d")).unwrap();
        building
            .builds_first(&[("d/f", "2\n"), ("d/g", "2\n")])
            .await;
        building.is_laid_out().await;
        assert_eq!(read(&path, "d/f"), "2\n");
        fs::remove_dir_all(sandbox.join("d")).unwrap();
        symlink(&outside, sandbox.join("d")).unwrap();
        building.builds_first(&[]).await;
        building.is_laid_out().await;
        cancel(building.coordinator(), building.task).await.unwrap();
        assert!(!path.exists());
        assert_eq!(held_in(&outside), 1);
        assert_eq!(read(&outside, "f"), "Mine\n");
    }

    #[tokio::test]
    async fn a_commit_with_too_many_files_is_not_checked_out() {
        let building = Building::of(&["schema"]).await;
        let sandbox = building.sandbox();
        let blob = git(&sandbox, &["rev-parse", "HEAD:README.md"]);
        let mut entry = format!("100644 blob {blob}");
        let file = building.directory.path().join("tree");
        for _ in 0..3 {
            let mut tree = String::new();
            for number in 0..256 {
                let _ = writeln!(tree, "{entry}\t{number:03}");
            }
            fs::write(&file, &tree).unwrap();
            let made = Command::new("sh")
                .current_dir(&sandbox)
                .args(["-c", &format!("git mktree < '{}'", file.display())])
                .output()
                .unwrap();
            let id = String::from_utf8(made.stdout).unwrap();
            entry = format!("040000 tree {}", id.trim_end());
        }
        let tree = entry.rsplit(' ').next().unwrap();
        let base = git(&sandbox, &["commit-tree", tree, "-p", "HEAD", "-m", "Big"]);
        let head = git(&sandbox, &["commit-tree", tree, "-p", &base, "-m", "Same"]);
        let implemented = building.implement("schema", Some(&base), &head).await;
        implemented.unwrap();
        let refused = building.review_worktree().await;
        assert!(matches!(refused, Err(OpenReviewError::TooLarge(_))));
        assert_eq!(held_in(&building.coordinator().review_worktrees), 0);
        assert_eq!(building.worktrees(), 0);
    }
}
