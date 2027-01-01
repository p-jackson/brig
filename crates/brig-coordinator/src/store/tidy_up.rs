use std::collections::BTreeSet;
use std::path::PathBuf;

use brig_domain::TaskId;
use jiff::Timestamp;
use sqlx::{query, query_scalar};

use super::Store;
use crate::StoreError;
use crate::git::GitError;
use crate::tidy_up::TidyUpError;

pub struct Untidied {
    pub claim: i64,
    pub task: TaskId,
    pub checkout: PathBuf,
}

impl Store {
    pub async fn checkouts(&self) -> Result<Vec<PathBuf>, StoreError> {
        query!(
            r#"SELECT path AS "path!" FROM repositories
               UNION SELECT checkout FROM workers WHERE checkout IS NOT NULL"#
        )
        .map(|row| PathBuf::from(row.path))
        .fetch_all(&self.reading)
        .await
        .map_err(StoreError::Read)
    }

    pub async fn untidied(&self, task: Option<TaskId>) -> Result<Vec<Untidied>, StoreError> {
        let task = task.map(|task| task.0);
        query!(
            r#"SELECT claims.id AS "id!", claims.task_id, workers.checkout AS "checkout!"
               FROM claims JOIN workers ON workers.id = claims.worker_id
               WHERE claims.tidied_at_ms IS NULL
                   AND workers.checkout IS NOT NULL AND (?1 IS NULL OR claims.task_id = ?1)
                   AND (claims.has_fetched AND claims.ended_at_ms IS NOT NULL
                        OR EXISTS (SELECT 1 FROM changes WHERE claim_id = claims.id
                                   AND (claims.ended_at_ms IS NOT NULL
                                        OR dropped_by IS NOT NULL)))
               ORDER BY claims.id"#,
            task
        )
        .map(|row| Untidied {
            claim: row.id,
            task: TaskId(row.task_id),
            checkout: row.checkout.into(),
        })
        .fetch_all(&self.reading)
        .await
        .map_err(StoreError::Read)
    }

    pub async fn tidy(
        &self,
        left: &Untidied,
        at: Timestamp,
        forget_refs_but: impl AsyncFnOnce(BTreeSet<String>) -> Result<(), GitError>,
    ) -> Result<(), TidyUpError> {
        let mut transaction = self.begin_change().await?;
        let has_a_kept_commit = query_scalar!(
            r#"SELECT EXISTS (SELECT 1 FROM kept_commits
                   JOIN moves ON moves.id = kept_commits.move_id
                   JOIN claims ON claims.id = moves.claim_id
                   WHERE claims.task_id = ?1 AND kept_commits.deleted_at_ms IS NULL)
               AS "has_a_kept_commit!: bool""#,
            left.task.0
        )
        .fetch_one(&mut *transaction)
        .await?;
        if has_a_kept_commit {
            return Ok(());
        }
        let still_needed = query_scalar!(
            "SELECT changes.key FROM changes
                 JOIN claims ON claims.id = changes.claim_id
                 JOIN workers ON workers.id = claims.worker_id
             WHERE claims.task_id = ?1 AND claims.ended_at_ms IS NULL
                 AND changes.head IS NOT NULL
                 AND workers.checkout = (SELECT checkout FROM workers JOIN claims AS ended
                                             ON ended.worker_id = workers.id WHERE ended.id = ?2)",
            left.task.0,
            left.claim
        )
        .fetch_all(&mut *transaction)
        .await?;
        forget_refs_but(still_needed.into_iter().collect()).await?;
        let at = at.as_millisecond();
        query!(
            "UPDATE claims SET tidied_at_ms = ?1 WHERE id = ?2 AND ended_at_ms IS NOT NULL",
            at,
            left.claim
        )
        .execute(&mut *transaction)
        .await?;
        transaction.commit().await?;
        Ok(())
    }
}
