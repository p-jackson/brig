use std::collections::{BTreeMap, BTreeSet};
use std::error::Error;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

use brig_domain::{ChangeKey, CommitId, TaskId, TaskState};
use jiff::Timestamp;
use tokio::sync::{self, OwnedMutexGuard};

use crate::git::{GitError, RegisteredCheckout, ref_of_a_report};
use crate::review_worktree::{
    Edit, Left, Look, ReviewWorktree, WorktreeError, is_gone, unfinished,
};
use crate::store::{KeptCommit, StoredWorktree, ToReview};
use crate::tidy_up::TidyUpError;
use crate::{Change, Coordinator, Door, StoreError, Unknown, Update};

/// A Task's work, laid out in a worktree for the Operator to read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Review {
    /// Where the worktree is.
    pub path: PathBuf,
    /// The commit that the worktree is at, or that Brig last put it at when it is at another.
    pub commit: CommitId,
    /// What the Operator changed in the worktree, which was then left as it is.
    pub edit: Option<Edit>,
    /// The registered checkout it is a worktree of.
    pub checkout: PathBuf,
    /// The git settings that may name a program by a relative path, so that git run in the
    /// worktree could run a file of the Worker's.
    pub settings_that_may_run_its_files: Vec<String>,
    /// Every implemented Change of the Task, lowest first, with its newest commits. Empty for a
    /// report Task.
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
    /// The title of that Task.
    pub title: String,
    /// When it was kept.
    pub kept_at: Timestamp,
    /// Where it is. For a commit this is the registered checkout that holds it.
    pub path: PathBuf,
    /// The commit handed in with a report. None for a review worktree.
    pub commit: Option<CommitId>,
}

/// What is left when a Leftover is deleted.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DeletedLeftover {
    /// The ref that may still hold the commit, because its checkout is missing. It is deleted when
    /// the Coordinator starts and the checkout is back.
    pub remaining_ref: Option<RemainingRef>,
    /// The review worktree of the commit, which is now a Leftover of its own.
    pub worktree: Option<Leftover>,
}

/// A ref in a checkout that is missing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemainingRef {
    /// Its full name.
    pub name: String,
    /// Where the checkout was.
    pub checkout: PathBuf,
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
    /// The worktree's directory is gone, and git keeps something of the Operator's from it.
    #[error(
        "{} is gone, but {edit}, which git still keeps: `git -C {} worktree repair <its new \
         path>` if you moved it, or `git -C {} worktree remove --force --force {}` to throw that \
         away",
        path.display(), checkout.display(), checkout.display(), path.display()
    )]
    Moved {
        /// Where the worktree was.
        path: PathBuf,
        /// The checkout it is of.
        checkout: PathBuf,
        /// What git keeps.
        edit: Edit,
    },
    /// The checkout that an earlier worktree of the Task belongs to is gone.
    #[error(
        "{} belongs to the checkout {}, which is gone, so git cannot say whether you edited it: \
         `brig leftover delete {leftover}` deletes it",
        path.display(), checkout.display()
    )]
    CheckoutGone {
        /// Where the worktree is.
        path: PathBuf,
        /// Where the checkout was.
        checkout: PathBuf,
        /// The id of the Leftover that the worktree is.
        leftover: i64,
    },
    /// The checkout that holds the commit of a report is missing.
    #[error(
        "the commit of Task {task} is kept in the checkout {}, which is missing: put it back, or \
         `brig leftover delete {leftover}` if you do not want the commit",
        checkout.display()
    )]
    CheckoutOfCommitGone {
        /// The Task.
        task: TaskId,
        /// Where the checkout was.
        checkout: PathBuf,
        /// The id of the Leftover that the commit is.
        leftover: i64,
    },
    /// Another git may be at work in the worktree.
    #[error(
        "{} is there, so git may be running in the worktree: run this again when it has ended, or \
         delete that file if none is",
        .0.display()
    )]
    Busy(PathBuf),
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
    /// Its directory is gone, and git keeps something of the Operator's from it.
    #[error(transparent)]
    Moved(OpenReviewError),
    /// Something that Brig did not make is where the worktree goes.
    #[error("{} is in the way, and Brig did not make it: move it first", .0.display())]
    InTheWay(PathBuf),
    /// Git does not know what is there as the worktree, so it may be something else.
    #[error(
        "git does not know {} as the review worktree, so it may be something else: delete it \
         yourself or move it, then run this again",
        .0.display()
    )]
    NotKnown(PathBuf),
    /// Git or the file system failed, and what is left of it is still a Leftover.
    #[error("could not delete all of {}, which is still a Leftover", path.display())]
    Failed {
        /// Where the Leftover is.
        path: PathBuf,
        /// What the attempt ended in.
        source: Box<dyn Error + Send + Sync>,
    },
    /// Git could not let go of a report's commit, which is still a Leftover.
    #[error(
        "could not delete the commit {commit} from {}, so it is still a Leftover",
        checkout.display()
    )]
    CommitNotDeleted {
        /// The commit.
        commit: CommitId,
        /// The registered checkout that holds it.
        checkout: PathBuf,
        /// What the attempt ended in.
        source: GitError,
    },
    /// The database failed.
    #[error(transparent)]
    Store(#[from] StoreError),
}

enum Found {
    Nothing,
    AsLeft(CommitId),
    Edited(Edit, CommitId),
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
    /// Makes a worktree at the newest commits of a Task that a Worker holds, or at the commit that
    /// is kept of a report Task, or moves the one there is, unless the Operator edited it.
    ///
    /// Once begun this runs to its end, also when the caller stops waiting for it.
    pub async fn open_review(self: &Arc<Self>, task: TaskId) -> Result<Review, OpenReviewError> {
        self.to_its_end(move |coordinator| async move {
            let alone = coordinator.reviewing.alone(task).await;
            let review = coordinator.lay_out(task).await;
            drop(alone);
            coordinator.tell(Update::Leftovers);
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
            .map(|leftover| {
                let (path, commit) = match leftover.commit {
                    None => (self.path_of_review(leftover.task), None),
                    Some(kept) => (kept.checkout, Some(kept.id)),
                };
                Leftover {
                    id: leftover.id,
                    task: leftover.task,
                    title: leftover.title,
                    kept_at: leftover.kept_at,
                    path,
                    commit,
                }
            })
            .collect())
    }

    /// Deletes a Leftover, with whatever the Operator changed in it, and records it. Answers with
    /// what is left of it.
    ///
    /// Once begun this runs to its end, also when the caller stops waiting for it.
    pub async fn delete_leftover(
        self: &Arc<Self>,
        id: i64,
        door: Door,
    ) -> Result<DeletedLeftover, DeleteLeftoverError> {
        self.to_its_end(move |coordinator| async move {
            let (task, remaining_ref) = coordinator.delete(id, door).await?;
            coordinator.tell(Update::Task(task));
            coordinator.tidy_up_refs(Some(task)).await;
            coordinator.tidy_up_worktrees(Some(task)).await;
            coordinator.packs_to_tidy.notify_one();
            let mut left = coordinator.leftovers().await?.into_iter();
            Ok(DeletedLeftover {
                remaining_ref,
                worktree: left.find(|left| left.task == task && left.commit.is_none()),
            })
        })
        .await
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

    async fn lay_out(self: &Arc<Self>, task: TaskId) -> Result<Review, OpenReviewError> {
        let wanted = self.store.to_review(task).await?;
        if let Some(leftover) = wanted.kept_as
            && is_gone(&wanted.checkout)
        {
            return Err(OpenReviewError::CheckoutOfCommitGone {
                task,
                checkout: wanted.checkout,
                leftover,
            });
        }
        let failed = |error| could_not_make(task, error);
        fs::create_dir_all(&self.review_worktrees).map_err(|error| failed(error.into()))?;
        let path = self.path_of_review(task);
        let worktree = self.worktree_at(&wanted.checkout, &path);
        let before = self.store.review_worktree_of(task).await?;
        let checkout = before.as_ref().map(|before| before.checkout.clone());
        let checkout = checkout.unwrap_or_else(|| wanted.checkout.clone());
        let finished = self.worktree_at(&checkout, &path);
        let finished = finished.finish_what_was_cut_short().await;
        if !finished.map_err(|error| failed(error.into()))? {
            return Err(OpenReviewError::InTheWay(path));
        }
        let mut stands_at = None;
        if let Some(before) = before {
            match self.find(task, &before, &wanted, &path).await? {
                Found::Edited(edit, commit) => {
                    let worktree = self.worktree_at(&before.checkout, &path);
                    let settings = worktree.settings_that_may_run_its_files().await;
                    return Ok(Review {
                        commit,
                        edit: Some(edit),
                        settings_that_may_run_its_files: settings
                            .map_err(|error| failed(error.into()))?,
                        checkout: before.checkout,
                        changes: wanted.changes,
                        path,
                    });
                }
                Found::AsLeft(commit) => stands_at = Some(commit),
                Found::Nothing => {
                    let at = self.clock.now();
                    self.store.record_deleted_worktree(before.id, at).await?;
                }
            }
        }
        if stands_at.is_none() && worktree.is_there() {
            return Err(OpenReviewError::InTheWay(path));
        }
        if stands_at.is_none()
            && let Some(left) = self.store.last_left(task).await?
        {
            let edit = worktree.forget_the_missing(&left).await;
            if let Some(edit) = edit.map_err(|error| failed(error.into()))? {
                return Err(moved(&worktree, edit));
            }
        }
        let is_small_enough = worktree.refuse_what_is_too_large(&wanted.head).await;
        is_small_enough.map_err(failed)?;
        let at = self.clock.now();
        let begun = self
            .store
            .begin_review_worktree(task, &wanted, stands_at.as_ref(), at);
        let id = begun.await?;
        if stands_at.is_some() {
            worktree.move_to(&wanted.head).await.map_err(failed)?;
        } else if let Err(error) = worktree.make(&wanted.head).await {
            let is_in_the_way = worktree.is_there() && {
                let deleted = worktree.delete_unfinished().await;
                !deleted.map_err(|error| failed(error.into()))?
            };
            let at = self.clock.now();
            self.store.record_deleted_worktree(id, at).await?;
            return Err(if is_in_the_way {
                OpenReviewError::InTheWay(path)
            } else {
                failed(error)
            });
        }
        let at = self.clock.now();
        let finished = self.store.finish_review_worktree(id, wanted.claim, at);
        finished.await?;
        let settings = worktree.settings_that_may_run_its_files().await;
        Ok(Review {
            commit: wanted.head,
            edit: None,
            settings_that_may_run_its_files: settings.map_err(|error| failed(error.into()))?,
            checkout: wanted.checkout,
            changes: wanted.changes,
            path,
        })
    }

    async fn find(
        self: &Arc<Self>,
        task: TaskId,
        before: &StoredWorktree,
        wanted: &ToReview,
        path: &Path,
    ) -> Result<Found, OpenReviewError> {
        let failed = |error: GitError| could_not_make(task, error.into());
        let worktree = self.worktree_at(&before.checkout, path);
        let Some(left) = left_at(before) else {
            if !worktree.is_there() {
                worktree.forget().await.map_err(failed)?;
            } else if !worktree.delete_unfinished().await.map_err(failed)? {
                return Err(OpenReviewError::InTheWay(path.into()));
            }
            return Ok(Found::Nothing);
        };
        if !worktree.is_there() {
            return match worktree.forget_the_missing(&left).await.map_err(failed)? {
                None => Ok(Found::Nothing),
                Some(edit) => Err(moved(&worktree, edit)),
            };
        }
        if worktree.checkout_is_gone() && before.is_over {
            let leftover = if let Some(leftover) = before.leftover {
                leftover
            } else {
                let at = self.clock.now();
                self.keep_as_leftover(before.id, at).await?
            };
            return Err(OpenReviewError::CheckoutGone {
                path: path.into(),
                checkout: before.checkout.clone(),
                leftover,
            });
        }
        if before.checkout != wanted.checkout {
            let edit = worktree.delete_unless_edited(&left).await;
            return Ok(match edit.map_err(failed)? {
                None => Found::Nothing,
                Some(edit) => Found::Edited(edit, left.head),
            });
        }
        let look = worktree.look(&left).await.map_err(failed)?;
        if let Look::Edited(edit, commit) = look {
            return Ok(Found::Edited(edit, commit));
        }
        let failed = |error| could_not_make(task, error);
        let was_cut_short = left.next.is_some();
        let is_free = worktree.refuse_when_busy(was_cut_short).await;
        is_free.map_err(failed)?;
        if let Look::AsLeft(commit) = look {
            return Ok(Found::AsLeft(commit));
        }
        let edit = worktree.delete_unless_edited(&left).await;
        Ok(match edit.map_err(|error| failed(error.into()))? {
            None => Found::Nothing,
            Some(edit) => Found::Edited(edit, left.head),
        })
    }

    async fn delete(
        &self,
        id: i64,
        door: Door,
    ) -> Result<(TaskId, Option<RemainingRef>), DeleteLeftoverError> {
        let find = async || {
            let leftovers = self.store.leftovers().await?.into_iter();
            let mut wanted = leftovers.filter(|leftover| leftover.id == id);
            let found = wanted.next().ok_or(Unknown::Leftover(id))?;
            Ok::<_, DeleteLeftoverError>(found)
        };
        let task = find().await?.task;
        let _alone = self.reviewing.alone(task).await;
        let change = Change::LeftoverDeleted {
            leftover_id: id,
            task_id: task.0,
        };
        if let Some(kept) = find().await?.commit {
            let remaining = self.delete_commit(id, task, kept, change, door).await?;
            return Ok((task, remaining));
        }
        let stored = self.store.review_worktree_of(task).await?;
        let stored = stored.ok_or(Unknown::Leftover(id))?;
        let path = self.path_of_review(task);
        let worktree = self.worktree_at(&stored.checkout, &path);
        let failed = |source: GitError| DeleteLeftoverError::Failed {
            path: path.clone(),
            source: source.into(),
        };
        if !worktree.finish_what_was_cut_short().await.map_err(failed)? {
            return Err(DeleteLeftoverError::InTheWay(path));
        }
        if worktree.is_there() {
            if worktree.is_locked().await.map_err(failed)? {
                return Err(DeleteLeftoverError::Locked(path));
            }
            if !worktree.is_known().await.map_err(failed)? {
                return Err(DeleteLeftoverError::NotKnown(path));
            }
            worktree.delete().await.map_err(failed)?;
        } else if let Some(left) = left_at(&stored) {
            let edit = worktree.forget_the_missing(&left).await.map_err(failed)?;
            if let Some(edit) = edit {
                return Err(DeleteLeftoverError::Moved(moved(&worktree, edit)));
            }
        } else {
            worktree.forget().await.map_err(failed)?;
        }
        let at = self.clock.now();
        let recorded = self
            .store
            .record_deleted_leftover(stored.id, change, at, door);
        recorded.await?;
        Ok((task, None))
    }

    async fn delete_commit(
        &self,
        leftover: i64,
        task: TaskId,
        kept: KeptCommit,
        change: Change,
        door: Door,
    ) -> Result<Option<RemainingRef>, DeleteLeftoverError> {
        let checkout_is_gone = is_gone(&kept.checkout);
        let forget = async {
            if checkout_is_gone {
                return Ok(());
            }
            let checkout = RegisteredCheckout::at(&self.clock, &kept.checkout);
            checkout.forget(task, &BTreeSet::new()).await
        };
        let at = self.clock.now();
        let store = &self.store;
        let deleted = Box::pin(store.delete_kept_commit(leftover, change, at, door, forget));
        match deleted.await {
            Ok(()) => Ok(checkout_is_gone.then(|| RemainingRef {
                name: ref_of_a_report(task),
                checkout: kept.checkout,
            })),
            Err(TidyUpError::Store(error)) => Err(error.into()),
            Err(TidyUpError::Git(source)) => Err(DeleteLeftoverError::CommitNotDeleted {
                commit: kept.id,
                checkout: kept.checkout,
                source,
            }),
        }
    }

    pub(crate) async fn finish_worktrees_that_were_cut_short(&self) {
        let tasks = match unfinished(&self.review_worktrees) {
            Ok(tasks) => tasks,
            Err(error) => {
                tracing::warn!(%error, "could not look through the review worktrees");
                return;
            }
        };
        for task in tasks {
            let _alone = self.reviewing.alone(task).await;
            let path = self.path_of_review(task);
            let stored = match self.store.review_worktree_of(task).await {
                Ok(stored) => stored,
                Err(error) => {
                    let error: &dyn Error = &error;
                    tracing::warn!(%task, error, "could not read a review worktree's record");
                    continue;
                }
            };
            let Some(stored) = stored else {
                continue;
            };
            let worktree = self.worktree_at(&stored.checkout, &path);
            let finished = worktree.finish_what_was_cut_short().await;
            let path = path.display();
            match finished {
                Ok(true) => {}
                Ok(false) => tracing::warn!(%path, "something is in the way of a review worktree"),
                Err(error) => {
                    tracing::warn!(%path, %error, "could not finish with a review worktree");
                }
            }
        }
    }

    pub(crate) async fn tidy_up_worktrees_when_told(self: &Arc<Self>) {
        loop {
            self.worktrees_to_tidy.notified().await;
            self.tidy_up_worktrees(None).await;
            self.packs_to_tidy.notify_one();
        }
    }

    pub(crate) async fn tidy_up_worktrees(self: &Arc<Self>, task: Option<TaskId>) {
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

    async fn tidy_up_worktree(self: &Arc<Self>, task: TaskId) -> Result<(), StoreError> {
        let stored = self.store.review_worktree_of(task).await?;
        let Some(over) = stored.filter(|stored| stored.is_over) else {
            return Ok(());
        };
        let path = self.path_of_review(task);
        let worktree = self.worktree_at(&over.checkout, &path);
        let tidied = async {
            if !worktree.finish_what_was_cut_short().await? {
                return Ok(false);
            }
            match left_at(&over) {
                Some(left) if !worktree.is_there() => {
                    Ok(worktree.forget_the_missing(&left).await?.is_none())
                }
                _ if over.leftover.is_some() => Ok(false),
                Some(left) => Ok(worktree.delete_unless_edited(&left).await?.is_none()),
                None if worktree.is_there() => {
                    worktree.delete_unfinished().await?;
                    Ok(true)
                }
                None => worktree.forget().await.map(|()| true),
            }
        };
        let is_gone = tidied.await.unwrap_or_else(|error: GitError| {
            let path = path.display();
            tracing::warn!(%path, %error, "kept a review worktree that could not be deleted");
            false
        });
        let at = self.clock.now();
        if is_gone {
            let deleted = self.to_its_end(move |coordinator| async move {
                let store = &coordinator.store;
                store.record_deleted_worktree(over.id, at).await?;
                if over.leftover.is_some() {
                    coordinator.tell(Update::Leftovers);
                }
                Ok::<_, StoreError>(())
            });
            deleted.await?;
        } else if over.leftover.is_none() {
            self.keep_as_leftover(over.id, at).await?;
        }
        Ok(())
    }

    async fn keep_as_leftover(
        self: &Arc<Self>,
        worktree: i64,
        at: Timestamp,
    ) -> Result<i64, StoreError> {
        self.to_its_end(move |coordinator| async move {
            let leftover = coordinator.store.keep_as_leftover(worktree, at).await?;
            coordinator.tell(Update::Leftovers);
            Ok(leftover)
        })
        .await
    }
}

fn left_at(stored: &StoredWorktree) -> Option<Left> {
    Some(Left {
        head: stored.head.clone()?,
        next: stored.next_head.clone(),
    })
}

fn moved(worktree: &ReviewWorktree<'_>, edit: Edit) -> OpenReviewError {
    OpenReviewError::Moved {
        path: worktree.path.into(),
        checkout: worktree.checkout.into(),
        edit,
    }
}

fn could_not_make(task: TaskId, error: WorktreeError) -> OpenReviewError {
    match error {
        WorktreeError::TooLarge => OpenReviewError::TooLarge(task),
        WorktreeError::Busy(lock) => OpenReviewError::Busy(lock),
        WorktreeError::Git(source) => OpenReviewError::Failed {
            task,
            source: source.into(),
        },
    }
}

#[cfg(test)]
mod tests {
    use std::fmt::Write;
    use std::fs::{File, Permissions};
    use std::os::unix::fs::{PermissionsExt, symlink};
    use std::process::Command;
    use std::time::SystemTime;

    use brig_domain::{HistoryFilter, WorkerRemoval};
    use brig_proto::host::RemoveWorkerRequest;

    use super::*;
    use crate::checkout;
    use crate::claims::tests::{cancel, release, start};
    use crate::implementing::tests::{Building, git};

    type Work = fn(&Path);

    impl Building {
        async fn review_worktree(&self) -> Result<Review, OpenReviewError> {
            let coordinator = &self.served.coordinator;
            coordinator.open_review(TaskId(self.task)).await
        }

        async fn is_laid_out(&self) -> PathBuf {
            let review = self.review_worktree().await.unwrap();
            assert_eq!(review.edit, None);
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

        async fn is_cancelled(&self) {
            cancel(self.coordinator(), self.task).await.unwrap();
            self.coordinator().tidy_up_worktrees(None).await;
        }

        async fn is_released(&self) {
            release(self.coordinator(), self.task).await.unwrap();
            self.coordinator().tidy_up_worktrees(None).await;
        }

        async fn is_built_again(&self, files: &[(&str, &str)]) {
            assert_eq!(start(self.coordinator(), self.worker).await, self.task);
            self.plans(&["schema"]).await;
            self.builds_first(files).await;
        }

        async fn deletes(&self, leftover: i64) -> Result<DeletedLeftover, DeleteLeftoverError> {
            let coordinator = &self.served.coordinator;
            coordinator.delete_leftover(leftover, Door::Socket).await
        }

        async fn is_cut_short(&self, moving_to: &str) {
            sqlx::query("UPDATE review_worktrees SET next_head = ?1")
                .bind(moving_to)
                .execute(self.coordinator().store.pool())
                .await
                .unwrap();
        }

        async fn leftovers(&self) -> Vec<Leftover> {
            self.coordinator().leftovers().await.unwrap()
        }
    }

    fn head_of(worktree: &Path) -> String {
        git(worktree, &["rev-parse", "HEAD"])
    }

    fn commits(worktree: &Path) {
        fs::write(worktree.join("a"), "mine\n").unwrap();
        git(
            worktree,
            &["commit", "--quiet", "--all", "--message", "Mine"],
        );
    }

    fn throw_away(checkout: &Path, worktree: &Path) {
        let remove = ["worktree", "remove", "--force", "--force"];
        git(
            checkout,
            &[&remove[..], &[worktree.to_str().unwrap()]].concat(),
        );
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
        assert_eq!(review.edit, None);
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
        let file = |name: &str| Edit::File(name.into());
        let edits: [(Work, Edit); 13] = [
            (
                |path| fs::write(path.join("a"), "mine\n").unwrap(),
                file("a"),
            ),
            (|path| fs::remove_file(path.join("a")).unwrap(), file("a")),
            (
                |path| fs::write(path.join("d/new"), "").unwrap(),
                file("d/new"),
            ),
            (
                |path| fs::write(path.join("notes.log"), "").unwrap(),
                file("notes.log"),
            ),
            (commits, Edit::Commits),
            (
                |path| {
                    let before = head_of(path);
                    commits(path);
                    git(path, &["checkout", "--quiet", "--detach", &before]);
                },
                Edit::Commits,
            ),
            (
                |path| drop(git(path, &["switch", "--quiet", "--force-create", "mine"])),
                Edit::Branch("mine".into()),
            ),
            (
                |path| drop(git(path, &["rm", "--quiet", "--cached", "a"])),
                file("a"),
            ),
            (
                |path| {
                    git(path, &["update-index", "--assume-unchanged", "a"]);
                    fs::write(path.join("a"), "mine\n").unwrap();
                },
                file("a"),
            ),
            (
                |path| drop(git(&path.join("d"), &["init", "--quiet"])),
                file("d/.git"),
            ),
            (
                |path| drop(git(path, &["worktree", "lock", path.to_str().unwrap()])),
                Edit::Locked,
            ),
            (
                |path| fs::set_permissions(path.join("a"), Permissions::from_mode(0o755)).unwrap(),
                file("a"),
            ),
            (
                |path| fs::remove_file(path.join(".git")).unwrap(),
                Edit::NotListed,
            ),
        ];
        for (number, (edit, found)) in edits.into_iter().enumerate() {
            let path = building.is_laid_out().await;
            let before = head_of(&path);
            edit(&path);
            let newest = building.builds_first(&[("c", &number.to_string())]).await;
            let review = building.review_worktree().await.unwrap();
            match (review.edit.unwrap(), &found) {
                (Edit::File(file), Edit::File(inside)) if inside.ends_with(".git") => {
                    assert!(file.starts_with(inside), "{}", file.display());
                }
                (edit, _) => assert_eq!(edit, found),
            }
            assert_eq!(review.commit.as_str(), before);
            assert_eq!(review.changes[0].head.as_str(), newest);
            assert_ne!(
                fs::read_to_string(path.join("c")).ok(),
                Some(number.to_string())
            );
            if found == Edit::NotListed {
                fs::remove_dir_all(&path).unwrap();
            } else {
                throw_away(&building.checkout(), &path);
            }
        }
    }

    #[tokio::test]
    async fn a_worktree_moved_away_with_work_in_it_keeps_what_git_holds() {
        let building = Building::of(&["schema"]).await;
        building.builds_first(&[("a", "1\n")]).await;
        let checkout = building.checkout();
        let stage: Work = |path| {
            fs::write(path.join("a"), "mine\n").unwrap();
            git(path, &["add", "a"]);
        };
        let lock: Work = |path| drop(git(path, &["worktree", "lock", path.to_str().unwrap()]));
        for (number, (work, kept)) in [
            (stage, Edit::Staged),
            (lock, Edit::Locked),
            (commits, Edit::Commits),
        ]
        .into_iter()
        .enumerate()
        {
            let path = building.is_laid_out().await;
            work(&path);
            let status = git(&path, &["status", "--porcelain"]);
            let away = building.directory.path().join(format!("away-{number}"));
            fs::rename(&path, &away).unwrap();
            let refused = building.review_worktree().await;
            let refused = refused.unwrap_err();
            let OpenReviewError::Moved { edit, .. } = &refused else {
                panic!("{refused}");
            };
            assert_eq!(*edit, kept);
            if number == 0 {
                throw_away(&checkout, &path);
                continue;
            }
            let repair = ["worktree", "repair", away.to_str().unwrap()];
            git(&checkout, &repair);
            building.is_laid_out().await;
            assert_eq!(git(&away, &["status", "--porcelain"]), status);
        }
        building.is_cancelled().await;
        assert_eq!(building.worktrees(), 2);
        assert_eq!(building.leftovers().await, []);
    }

    #[tokio::test]
    async fn a_branch_outlives_the_directory_it_was_checked_out_in() {
        let building = Building::of(&["schema"]).await;
        building.builds_first(&[("a", "1\n")]).await;
        let path = building.is_laid_out().await;
        git(&path, &["switch", "--quiet", "--create", "mine"]);
        commits(&path);
        let mine = head_of(&path);
        fs::remove_dir_all(&path).unwrap();
        building.is_laid_out().await;
        assert_eq!(git(&building.checkout(), &["rev-parse", "mine"]), mine);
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
        building.is_released().await;
        assert!(!path.exists());
        assert_eq!((building.worktrees(), building.refs()), (1, vec![]));
        assert_eq!(held_in(&coordinator.review_worktrees), 0);
        assert_eq!(head_of(&other), building.start);
        let refused = building.review_worktree().await;
        assert!(matches!(
            refused,
            Err(OpenReviewError::NothingImplemented(_))
        ));

        building.is_built_again(&[("a", "2\n")]).await;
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
        coordinator.tidy_up_worktrees(None).await;
        assert!(!path.exists());
        building.is_cancelled().await;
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
        building.is_released().await;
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
        building.is_built_again(&[("a", "2\n")]).await;
        assert!(building.review_worktree().await.unwrap().edit.is_some());
        assert_eq!(building.leftovers().await, kept);
        fs::remove_file(&notes).unwrap();
        building.is_laid_out().await;
        assert_eq!(building.leftovers().await, []);

        fs::write(&notes, "Mine\n").unwrap();
        building.is_cancelled().await;
        let again = building.leftovers().await[0].id;
        assert_ne!(again, kept[0].id);
        let refused = building.deletes(kept[0].id).await;
        assert!(matches!(refused, Err(DeleteLeftoverError::Unknown(_))));
        let named = path.to_str().unwrap();
        git(&building.checkout(), &["worktree", "lock", named]);
        let refused = building.deletes(again).await;
        assert!(matches!(refused, Err(DeleteLeftoverError::Locked(_))));
        assert!(notes.exists());
        git(&building.checkout(), &["worktree", "unlock", named]);
        building.deletes(again).await.unwrap();
        assert_eq!(held_in(&building.coordinator().review_worktrees), 0);
        assert_eq!(building.leftovers().await, []);
        assert_eq!(building.worktrees(), 0);
        let refused = building.deletes(again).await;
        assert!(matches!(refused, Err(DeleteLeftoverError::Unknown(_))));
    }

    #[tokio::test]
    async fn a_worktree_whose_checkout_is_away_is_a_leftover_that_can_be_deleted() {
        let building = Building::of(&["schema"]).await;
        building.builds_first(&[("a", "1\n")]).await;
        let path = building.is_laid_out().await;
        let away = building.directory.path().join("away");
        fs::rename(building.checkout(), &away).unwrap();
        building.is_cancelled().await;
        assert!(path.exists());
        let kept = building.leftovers().await[0].id;
        building.deletes(kept).await.unwrap();
        assert!(!path.exists());
    }

    #[tokio::test]
    async fn a_leftover_deleted_by_hand_is_gone_after_a_restart() {
        let building = Building::of(&["schema"]).await;
        building.builds_first(&[("a", "1\n")]).await;
        let path = building.is_laid_out().await;
        fs::write(path.join("a"), "mine\n").unwrap();
        building.is_cancelled().await;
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
        building.is_cancelled().await;
        building.coordinator().tidy_up_after_the_last_run().await;
        assert_eq!(read(&path, "notes"), "Mine\n");
    }

    #[tokio::test]
    async fn a_worktree_that_was_not_finished_is_made_again() {
        let building = Building::of(&["schema"]).await;
        building.builds_first(&[("a", "1\n")]).await;
        let path = building.is_laid_out().await;
        let pool = building.coordinator().store.pool();
        let unfinished = "UPDATE review_worktrees SET next_head = head, head = NULL";
        let cut_short = async || {
            sqlx::query(unfinished).execute(pool).await.unwrap();
            fs::remove_file(path.join("a")).unwrap();
            let lock = ["worktree", "lock", "--reason", "initializing"];
            let named = path.to_str().unwrap();
            git(&building.checkout(), &[&lock[..], &[named]].concat());
        };
        cut_short().await;
        building.is_laid_out().await;
        assert_eq!(read(&path, "a"), "1\n");
        cut_short().await;
        fs::remove_dir_all(&path).unwrap();
        building.is_laid_out().await;
        cut_short().await;
        building.is_cancelled().await;
        assert_eq!(held_in(&building.coordinator().review_worktrees), 0);
        assert_eq!(building.leftovers().await, []);
        assert_eq!(building.worktrees(), 0);
    }

    #[tokio::test]
    async fn a_move_that_was_cut_short_is_finished_and_not_taken_for_an_edit() {
        let building = Building::of(&["schema"]).await;
        building
            .builds_first(&[("a", "1\n"), ("b", "1\n"), ("gone", "1\n"), ("same", "1\n")])
            .await;
        let path = building.is_laid_out().await;
        fs::remove_file(building.sandbox().join("gone")).unwrap();
        let next = [("a", "2\n"), ("b", "long\n"), ("c", "2\n"), ("d", "2\n")];
        let moved = building.builds_first(&next).await;
        let write = |file: &str, text: &str| fs::write(path.join(file), text).unwrap();
        let half_done = || {
            write("a", "2\n");
            write("b", "lon");
            write("c", "2\n");
            fs::remove_file(path.join("gone")).unwrap();
        };
        building.is_cut_short(&moved).await;
        half_done();
        write("mine", "Mine\n");
        let review = building.review_worktree().await.unwrap();
        assert_eq!(review.edit, Some(Edit::File("mine".into())));
        fs::remove_file(path.join("mine")).unwrap();
        fs::remove_file(path.join("same")).unwrap();
        let review = building.review_worktree().await.unwrap();
        assert_eq!(review.edit, Some(Edit::File("same".into())));
        write("same", "1\n");

        let lock = building.checkout().join(".git/worktrees");
        let lock = lock.join(building.task.to_string());
        let locks = lock.clone();
        let lock = lock.join("index.lock");
        let made = File::create(&lock).unwrap();
        let busy = building.review_worktree().await;
        assert!(matches!(busy, Err(OpenReviewError::Busy(_))));
        made.set_modified(SystemTime::UNIX_EPOCH).unwrap();
        let newest = building.builds_first(&[("e", "3\n")]).await;
        assert_eq!(building.is_laid_out().await, path);
        assert_eq!(head_of(&path), newest);
        assert_eq!(git(&path, &["status", "--porcelain"]), "");
        assert!(!path.join("gone").exists());

        fs::create_dir_all(locks.join("logs")).unwrap();
        for lock in ["index.lock", "HEAD.lock", "logs/HEAD.lock"].map(|lock| locks.join(lock)) {
            fs::write(&lock, "").unwrap();
            let busy = building.review_worktree().await;
            assert!(matches!(busy, Err(OpenReviewError::Busy(_))));
            assert!(lock.exists());
            fs::remove_file(&lock).unwrap();
        }

        let newer = building.builds_first(&[("e", "4\n")]).await;
        building.is_cut_short(&newer).await;
        git(&path, &["checkout", "--quiet", &newer]);
        write("e", "mine\n");
        let review = building.review_worktree().await.unwrap();
        assert_eq!(review.commit.as_str(), newer);
        write("e", "3\n");
        building.is_cancelled().await;
        assert_eq!(building.leftovers().await, []);
        assert!(!path.exists());
    }

    #[tokio::test]
    async fn a_file_saved_while_a_cut_short_move_is_checked_is_kept() {
        let building = Building::of(&["schema"]).await;
        building.builds_first(&[("a", "1\n"), ("b", "1\n")]).await;
        let path = building.is_laid_out().await;
        let moved = building.builds_first(&[("a", "2\n"), ("b", "2\n")]).await;
        building.is_cut_short(&moved).await;
        fs::write(path.join("a"), "2\n").unwrap();
        let (coordinator, checkout) = (building.coordinator(), building.checkout());
        let worktree = coordinator.worktree_at(&checkout, &path);
        let stored = coordinator.store.review_worktree_of(TaskId(building.task));
        let left = left_at(&stored.await.unwrap().unwrap()).unwrap();
        assert_eq!(worktree.look(&left).await.unwrap(), Look::HalfMoved);
        fs::write(path.join("b"), "mine\n").unwrap();
        let kept = worktree.delete_unless_edited(&left).await.unwrap();
        assert_eq!(kept, Some(Edit::File("b".into())));
        assert_eq!(read(&path, "b"), "mine\n");
        let review = building.review_worktree().await.unwrap();
        assert_eq!(review.edit, Some(Edit::File("b".into())));
        assert_eq!(read(&path, "b"), "mine\n");
    }

    #[tokio::test]
    async fn git_does_not_trust_the_times_of_the_files_it_checked_out() {
        let building = Building::of(&["schema"]).await;
        building.builds_first(&[("a", "1\n")]).await;
        let path = building.is_laid_out().await;
        let times = || {
            let listed = git(&path, &["ls-files", "--debug", "a"]);
            assert!(listed.contains("mtime: 0:0"), "{listed}");
        };
        times();
        building.builds_first(&[("a", "2\n")]).await;
        building.is_laid_out().await;
        times();
    }

    #[tokio::test]
    async fn a_directory_that_took_the_place_of_a_moved_leftover_is_not_deleted() {
        let building = Building::of(&["schema"]).await;
        building.builds_first(&[("a", "1\n")]).await;
        let path = building.is_laid_out().await;
        commits(&path);
        let mine = head_of(&path);
        building.is_released().await;
        let kept = building.leftovers().await[0].id;
        let away = building.directory.path().join("away");
        fs::rename(&path, &away).unwrap();
        fs::create_dir(&path).unwrap();
        fs::write(path.join("notes"), "Mine\n").unwrap();
        let elsewhere = building.directory.path().join("elsewhere");
        for checkout_is_gone in [false, true] {
            if checkout_is_gone {
                fs::rename(building.checkout(), &elsewhere).unwrap();
            }
            let refused = building.deletes(kept).await;
            assert!(matches!(refused, Err(DeleteLeftoverError::NotKnown(_))));
            assert_eq!(read(&path, "notes"), "Mine\n");
        }
        fs::rename(&elsewhere, building.checkout()).unwrap();
        assert_eq!(head_of(&away), mine);
        fs::remove_dir_all(&path).unwrap();
        let refused = building.deletes(kept).await;
        assert!(matches!(refused, Err(DeleteLeftoverError::Moved(_))));
        fs::rename(&away, &path).unwrap();
        fs::remove_file(path.join(".git")).unwrap();
        let refused = building.deletes(kept).await;
        assert!(matches!(refused, Err(DeleteLeftoverError::NotKnown(_))));
    }

    #[tokio::test]
    async fn moving_it_again_and_again_is_not_taken_for_the_operators_commits() {
        let building = Building::of(&["schema"]).await;
        building.builds_first(&[("a", "1\n")]).await;
        let path = building.is_laid_out().await;
        git(&path, &["checkout", "--quiet", "--detach", "HEAD"]);
        for text in ["2\n", "3\n", "4\n"] {
            git(
                &building.sandbox(),
                &["reset", "--quiet", "--hard", "HEAD~"],
            );
            building.builds_first(&[("a", text)]).await;
            building.is_laid_out().await;
        }
        building.is_cancelled().await;
        assert!(!path.exists());
    }

    #[tokio::test]
    async fn an_edit_made_while_it_is_being_deleted_is_kept() {
        let building = Building::of(&["schema"]).await;
        building.builds_first(&[("a", "1\n")]).await;
        let path = building.is_laid_out().await;
        let (coordinator, checkout) = (building.coordinator(), building.checkout());
        let worktree = coordinator.worktree_at(&checkout, &path);
        let stored = coordinator.store.review_worktree_of(TaskId(building.task));
        let left = left_at(&stored.await.unwrap().unwrap()).unwrap();
        let aside = path.with_file_name(format!(".checking-{}", building.task));
        worktree.set_aside().unwrap();
        fs::write(aside.join("a"), "mine\n").unwrap();
        let kept = worktree.delete_what_is_aside(&left).await.unwrap();
        assert_eq!(kept, Some(Edit::File("a".into())));
        assert_eq!(read(&path, "a"), "mine\n");

        worktree.set_aside().unwrap();
        fs::create_dir(&path).unwrap();
        fs::write(path.join("new"), "").unwrap();
        assert!(worktree.delete_what_is_aside(&left).await.is_err());
        let refused = building.review_worktree().await;
        assert!(matches!(refused, Err(OpenReviewError::InTheWay(_))));
        fs::remove_dir_all(&path).unwrap();
        coordinator.tidy_up_after_the_last_run().await;
        assert_eq!(read(&path, "a"), "mine\n");
        building.is_cancelled().await;
        assert_eq!(building.leftovers().await.len(), 1);
        assert_eq!(read(&path, "a"), "mine\n");
    }

    #[tokio::test]
    async fn a_leftover_that_cannot_be_deleted_stays_one() {
        let building = Building::of(&["schema"]).await;
        building.builds_first(&[("a", "1\n")]).await;
        let path = building.is_laid_out().await;
        let kept_in = building.coordinator().review_worktrees.clone();
        let close = |directory: &Path, mode| {
            fs::set_permissions(directory, Permissions::from_mode(mode)).unwrap();
        };
        fs::create_dir_all(path.join("cache/inner")).unwrap();
        fs::write(path.join("cache/inner/f"), "").unwrap();
        building.is_cancelled().await;
        let kept = building.leftovers().await[0].id;
        close(&kept_in, 0o555);
        let refused = building.deletes(kept).await;
        assert!(matches!(refused, Err(DeleteLeftoverError::Failed { .. })));
        close(&kept_in, 0o755);
        assert_eq!(building.leftovers().await[0].id, kept);
        assert_eq!(read(&path, "cache/inner/f"), "");

        let config = building.checkout().join(".git/config");
        let whole = fs::read(&config).unwrap();
        git(
            &building.checkout(),
            &["worktree", "lock", path.to_str().unwrap()],
        );
        fs::write(&config, "[broken").unwrap();
        let refused = building.deletes(kept).await;
        assert!(matches!(refused, Err(DeleteLeftoverError::Failed { .. })));
        fs::write(&config, whole).unwrap();
        let refused = building.deletes(kept).await;
        assert!(matches!(refused, Err(DeleteLeftoverError::Locked(_))));
        git(
            &building.checkout(),
            &["worktree", "unlock", path.to_str().unwrap()],
        );

        close(&path.join("cache/inner"), 0o555);
        close(&path.join("cache"), 0o555);
        building.deletes(kept).await.unwrap();
        assert_eq!(held_in(&kept_in), 0);
        assert_eq!(building.worktrees(), 0);
        let history = HistoryFilter::default();
        let changes = building.coordinator().history(&history).await.unwrap();
        let deleted = Change::LeftoverDeleted {
            leftover_id: kept,
            task_id: building.task,
        };
        assert!(changes.iter().any(|change| change.change == deleted));
    }

    #[tokio::test]
    async fn what_a_restart_finds_half_deleted_is_deleted() {
        let building = Building::of(&["schema"]).await;
        building.builds_first(&[("a", "1\n")]).await;
        let path = building.is_laid_out().await;
        commits(&path);
        building.is_cancelled().await;
        fs::rename(
            &path,
            path.with_file_name(format!(".deleted-{}", building.task)),
        )
        .unwrap();
        building.coordinator().tidy_up_after_the_last_run().await;
        assert_eq!(held_in(&building.coordinator().review_worktrees), 0);
        assert_eq!(building.leftovers().await, []);
        assert_eq!(building.worktrees(), 0);
    }

    #[tokio::test]
    async fn a_task_can_be_reviewed_again_after_its_leftover_was_deleted_by_hand() {
        let building = Building::of(&["schema"]).await;
        building.builds_first(&[("a", "1\n")]).await;
        let path = building.is_laid_out().await;
        fs::write(path.join("a"), "mine\n").unwrap();
        building.is_released().await;
        let kept = building.leftovers().await[0].id;
        fs::remove_dir_all(&path).unwrap();
        building.deletes(kept).await.unwrap();
        building.is_built_again(&[("a", "2\n")]).await;
        building.is_laid_out().await;

        commits(&path);
        building.is_released().await;
        let kept = building.leftovers().await[0].id;
        fs::remove_dir_all(&path).unwrap();
        let refused = building.deletes(kept).await;
        assert!(matches!(refused, Err(DeleteLeftoverError::Moved(_))));
        building.coordinator().tidy_up_worktrees(None).await;
        assert_eq!(building.leftovers().await[0].id, kept);
        throw_away(&building.checkout(), &path);
        building.deletes(kept).await.unwrap();
        building.is_built_again(&[("a", "3\n")]).await;
        building.is_laid_out().await;
    }

    #[tokio::test]
    async fn a_leftover_of_a_checkout_that_is_gone_is_named_when_it_is_in_the_way() {
        let building = Building::of(&["schema"]).await;
        building.builds_first(&[("a", "1\n")]).await;
        let path = building.is_laid_out().await;
        let pool = building.coordinator().store.pool();
        let ended = "UPDATE review_worktrees SET claim_id = (SELECT id FROM claims WHERE ended_at_ms \
                     IS NOT NULL)";
        building.is_released().await;
        building.is_built_again(&[("a", "2\n")]).await;
        building.is_laid_out().await;
        sqlx::query(ended).execute(pool).await.unwrap();
        let away = building.directory.path().join("away");
        fs::rename(building.checkout(), &away).unwrap();
        let refused = building.review_worktree().await;
        let Err(OpenReviewError::CheckoutGone { leftover, .. }) = refused else {
            panic!("{refused:?}");
        };
        building.deletes(leftover).await.unwrap();
        fs::rename(&away, building.checkout()).unwrap();
        building.is_laid_out().await;
        assert!(path.exists());
    }

    #[tokio::test]
    async fn settings_that_run_a_file_of_the_worker_are_named() {
        let building = Building::of(&["schema"]).await;
        building.builds_first(&[("a", "1\n")]).await;
        let review = building.review_worktree().await.unwrap();
        assert_eq!(review.settings_that_may_run_its_files, [""; 0]);
        let checkout = building.checkout();
        git(&checkout, &["config", "core.hooksPath", ".githooks"]);
        git(&checkout, &["config", "filter.x.clean", "tools/clean"]);
        let review = building.review_worktree().await.unwrap();
        let named = ["core.hookspath", "filter.x.clean"];
        assert_eq!(review.settings_that_may_run_its_files, named);
        assert_eq!(review.checkout, checkout);
        fs::write(review.path.join("a"), "mine\n").unwrap();
        let review = building.review_worktree().await.unwrap();
        assert!(review.edit.is_some());
        assert_eq!(review.settings_that_may_run_its_files, named);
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
        building.is_cancelled().await;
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
        building.is_cancelled().await;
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
