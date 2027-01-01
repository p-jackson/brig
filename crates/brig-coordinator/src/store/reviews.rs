use std::path::PathBuf;

use brig_domain::{CommitId, TaskId, TaskState};
use jiff::Timestamp;
use sqlx::query;
use sqlx::sqlite::SqliteConnection;

use super::Store;
use super::changes::record_change;
use super::moves::undecodable;
use super::progress::changes_of_claim;
use crate::review_worktree::Left;
use crate::reviews::{OpenReviewError, ReviewedChange};
use crate::{Change, Door, StoreError, Unknown};

pub struct ToReview {
    pub claim: i64,
    pub checkout: PathBuf,
    pub changes: Vec<ReviewedChange>,
    pub head: CommitId,
    pub kept_as: Option<i64>,
}

pub struct StoredWorktree {
    pub id: i64,
    pub checkout: PathBuf,
    pub head: Option<CommitId>,
    pub next_head: Option<CommitId>,
    pub leftover: Option<i64>,
    pub is_over: bool,
}

pub struct StoredLeftover {
    pub id: i64,
    pub task: TaskId,
    pub title: String,
    pub kept_at: Timestamp,
    pub commit: Option<KeptCommit>,
}

pub struct KeptCommit {
    pub id: CommitId,
    pub checkout: PathBuf,
}

impl Store {
    pub async fn to_review(&self, task: TaskId) -> Result<ToReview, OpenReviewError> {
        let mut transaction = self.reading.begin().await.map_err(StoreError::Read)?;
        let found = query!(
            r#"SELECT tasks.completed_at_ms IS NOT NULL AS "is_complete!: bool",
                   tasks.cancelled_at_ms IS NOT NULL AS "is_cancelled!: bool",
                   claims.id AS "claim?", workers.checkout
               FROM tasks
                   LEFT JOIN claims ON claims.task_id = tasks.id AND claims.ended_at_ms IS NULL
                   LEFT JOIN workers ON workers.id = claims.worker_id
               WHERE tasks.id = ?1"#,
            task.0
        )
        .fetch_optional(&mut *transaction)
        .await
        .map_err(StoreError::Read)?;
        let found = found.ok_or(Unknown::Task(task))?;
        if let Some(kept) = kept_commit_of(&mut transaction, task).await? {
            return Ok(kept);
        }
        for (has_ended, state) in [
            (found.is_complete, TaskState::Complete),
            (found.is_cancelled, TaskState::Cancelled),
        ] {
            if has_ended {
                return Err(OpenReviewError::TaskEnded { task, state });
            }
        }
        let nothing = OpenReviewError::NothingImplemented(task);
        let Some((claim, checkout)) = found.claim.zip(found.checkout) else {
            return Err(nothing);
        };
        let changes = changes_of_claim(&mut transaction, claim).await;
        let changes = changes.map_err(StoreError::Read)?.into_iter();
        let changes: Vec<_> = changes
            .filter_map(|change| {
                let commits = change.commits?;
                Some(ReviewedChange {
                    key: change.key,
                    base: commits.base,
                    head: commits.head,
                })
            })
            .collect();
        let Some(topmost) = changes.last() else {
            return Err(nothing);
        };
        Ok(ToReview {
            claim,
            checkout: checkout.into(),
            head: topmost.head.clone(),
            changes,
            kept_as: None,
        })
    }

    pub async fn review_worktree_of(
        &self,
        task: TaskId,
    ) -> Result<Option<StoredWorktree>, StoreError> {
        query!(
            r#"SELECT review_worktrees.id, workers.checkout AS "checkout!", head, next_head,
                   leftover_id AS leftover,
                   claims.ended_at_ms IS NOT NULL
                       AND NOT EXISTS (SELECT 1 FROM kept_commits
                                       JOIN moves ON moves.id = kept_commits.move_id
                                       WHERE moves.claim_id = claims.id
                                           AND kept_commits.deleted_at_ms IS NULL)
                       AS "is_over!: bool"
               FROM review_worktrees
                   JOIN claims ON claims.id = review_worktrees.claim_id
                   JOIN workers ON workers.id = claims.worker_id
               WHERE review_worktrees.task_id = ?1 AND deleted_at_ms IS NULL"#,
            task.0
        )
        .try_map(|row| {
            let commit = |id: Option<String>| id.map(|id| id.parse()).transpose();
            Ok(StoredWorktree {
                id: row.id,
                checkout: row.checkout.into(),
                head: commit(row.head).map_err(undecodable)?,
                next_head: commit(row.next_head).map_err(undecodable)?,
                leftover: row.leftover,
                is_over: row.is_over,
            })
        })
        .fetch_optional(&self.reading)
        .await
        .map_err(StoreError::Read)
    }

    pub async fn last_left(&self, task: TaskId) -> Result<Option<Left>, StoreError> {
        query!(
            r#"SELECT head AS "head!", next_head FROM review_worktrees
               WHERE task_id = ?1 AND head IS NOT NULL ORDER BY id DESC LIMIT 1"#,
            task.0
        )
        .try_map(|row| {
            let next = row.next_head.map(|id| id.parse()).transpose();
            Ok(Left {
                head: row.head.parse().map_err(undecodable)?,
                next: next.map_err(undecodable)?,
            })
        })
        .fetch_optional(&self.reading)
        .await
        .map_err(StoreError::Read)
    }

    pub async fn begin_review_worktree(
        &self,
        task: TaskId,
        wanted: &ToReview,
        stands_at: Option<&CommitId>,
        at: Timestamp,
    ) -> Result<i64, StoreError> {
        let (head, at) = (wanted.head.as_str(), at.as_millisecond());
        let stands_at = stands_at.map(CommitId::as_str);
        let mut change = self.begin_change().await?;
        let begun = query!(
            r#"INSERT INTO review_worktrees (task_id, claim_id, next_head, opened_at_ms)
                   VALUES (?1, ?2, ?3, ?4)
               ON CONFLICT (task_id) WHERE deleted_at_ms IS NULL
                   DO UPDATE SET next_head = excluded.next_head, head = COALESCE(?5, head)
               RETURNING id AS "id!""#,
            task.0,
            wanted.claim,
            head,
            at,
            stands_at
        )
        .fetch_one(&mut *change)
        .await?;
        change.commit().await?;
        Ok(begun.id)
    }

    pub async fn finish_review_worktree(
        &self,
        id: i64,
        claim: i64,
        at: Timestamp,
    ) -> Result<(), StoreError> {
        let at = at.as_millisecond();
        let mut change = self.begin_change().await?;
        query!(
            "UPDATE review_worktrees
             SET head = next_head, next_head = NULL, claim_id = ?1, opened_at_ms = ?2,
                 leftover_id = NULL
             WHERE id = ?3",
            claim,
            at,
            id
        )
        .execute(&mut *change)
        .await?;
        change.commit().await?;
        Ok(())
    }

    pub async fn record_deleted_worktree(&self, id: i64, at: Timestamp) -> Result<(), StoreError> {
        let at = at.as_millisecond();
        let mut change = self.begin_change().await?;
        query!(
            "UPDATE review_worktrees SET deleted_at_ms = ?1 WHERE id = ?2",
            at,
            id
        )
        .execute(&mut *change)
        .await?;
        change.commit().await?;
        Ok(())
    }

    pub async fn record_deleted_leftover(
        &self,
        worktree: i64,
        change: Change,
        at: Timestamp,
        door: Door,
    ) -> Result<(), StoreError> {
        let mut transaction = self.begin_change().await?;
        record_change(&mut transaction, at, door, change).await?;
        let at = at.as_millisecond();
        query!(
            "UPDATE review_worktrees SET deleted_at_ms = ?1 WHERE id = ?2",
            at,
            worktree
        )
        .execute(&mut *transaction)
        .await?;
        transaction.commit().await?;
        Ok(())
    }

    pub async fn keep_as_leftover(&self, id: i64, at: Timestamp) -> Result<i64, StoreError> {
        let at = at.as_millisecond();
        let mut transaction = self.begin_change().await?;
        let kept = query!("INSERT INTO leftovers (kept_at_ms) VALUES (?1)", at)
            .execute(&mut *transaction)
            .await?;
        let leftover = kept.last_insert_rowid();
        query!(
            "UPDATE review_worktrees SET leftover_id = ?1 WHERE id = ?2",
            leftover,
            id
        )
        .execute(&mut *transaction)
        .await?;
        transaction.commit().await?;
        Ok(leftover)
    }

    pub async fn tasks_with_worktrees_to_tidy(
        &self,
        task: Option<TaskId>,
    ) -> Result<Vec<TaskId>, StoreError> {
        let task = task.map(|task| task.0);
        query!(
            "SELECT review_worktrees.task_id FROM review_worktrees
                 JOIN claims ON claims.id = review_worktrees.claim_id
             WHERE review_worktrees.deleted_at_ms IS NULL
                 AND claims.ended_at_ms IS NOT NULL
                 AND NOT EXISTS (SELECT 1 FROM kept_commits
                                 JOIN moves ON moves.id = kept_commits.move_id
                                 WHERE moves.claim_id = claims.id
                                     AND kept_commits.deleted_at_ms IS NULL)
                 AND (?1 IS NULL OR review_worktrees.task_id = ?1)
             ORDER BY review_worktrees.id",
            task
        )
        .map(|row| TaskId(row.task_id))
        .fetch_all(&self.reading)
        .await
        .map_err(StoreError::Read)
    }

    pub async fn leftovers(&self) -> Result<Vec<StoredLeftover>, StoreError> {
        query!(
            r#"SELECT leftovers.id AS "id!", review_worktrees.task_id AS "task_id!",
                   tasks.title AS "title!", kept_at_ms AS "kept_at_ms!", NULL AS "commit?: String",
                   NULL AS "checkout?: String"
               FROM leftovers JOIN review_worktrees ON leftover_id = leftovers.id
                   JOIN tasks ON tasks.id = review_worktrees.task_id
               WHERE deleted_at_ms IS NULL
               UNION ALL
               SELECT leftovers.id, claims.task_id, tasks.title, kept_at_ms, moves.head,
                   workers.checkout
               FROM leftovers JOIN kept_commits ON leftover_id = leftovers.id
                   JOIN moves ON moves.id = kept_commits.move_id
                   JOIN claims ON claims.id = moves.claim_id
                   JOIN workers ON workers.id = claims.worker_id
                   JOIN tasks ON tasks.id = claims.task_id
               WHERE deleted_at_ms IS NULL
               ORDER BY 1"#
        )
        .try_map(|row| {
            let commit = row.commit.zip(row.checkout).map(|(id, checkout)| {
                Ok::<_, sqlx::Error>(KeptCommit {
                    id: id.parse().map_err(undecodable)?,
                    checkout: checkout.into(),
                })
            });
            Ok(StoredLeftover {
                commit: commit.transpose()?,
                id: row.id,
                task: TaskId(row.task_id),
                title: row.title,
                kept_at: Timestamp::from_millisecond(row.kept_at_ms).map_err(undecodable)?,
            })
        })
        .fetch_all(&self.reading)
        .await
        .map_err(StoreError::Read)
    }
}

async fn kept_commit_of(
    connection: &mut SqliteConnection,
    task: TaskId,
) -> Result<Option<ToReview>, StoreError> {
    query!(
        r#"SELECT claims.id AS "claim!", moves.head AS "head!", workers.checkout AS "checkout!",
               kept_commits.leftover_id AS "leftover!"
           FROM kept_commits JOIN moves ON moves.id = kept_commits.move_id
               JOIN claims ON claims.id = moves.claim_id
               JOIN workers ON workers.id = claims.worker_id
           WHERE claims.task_id = ?1 AND kept_commits.deleted_at_ms IS NULL"#,
        task.0
    )
    .try_map(|row| {
        Ok(ToReview {
            claim: row.claim,
            checkout: row.checkout.into(),
            changes: Vec::new(),
            head: row.head.parse().map_err(undecodable)?,
            kept_as: Some(row.leftover),
        })
    })
    .fetch_optional(connection)
    .await
    .map_err(StoreError::Read)
}
