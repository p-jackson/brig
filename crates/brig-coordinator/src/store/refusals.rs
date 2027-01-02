use brig_domain::{RefusalRowKind, TaskId};
use brig_proto::worker::RefusalReason;
use jiff::Timestamp;
use sqlx::query;
use sqlx::sqlite::SqliteConnection;

use super::Store;
use crate::refusals::Unwritten;
use crate::{RefusalRow, ShownRefusals, StoreError};

impl Store {
    pub async fn add_refusals(&self, refusals: &Unwritten) -> Result<(), StoreError> {
        let mut transaction = self.begin_change().await?;
        for (&(worker, kind), folded) in refusals {
            let kind = kind.as_str();
            let first_at = folded.first_at.as_millisecond();
            let last_at = folded.last_at.as_millisecond();
            let reason = folded.detail.reason.map(|reason| reason.as_str_name());
            let task = folded.detail.task.map(|task| task.0);
            query!(
                "INSERT INTO refusals
                     (worker_id, kind, count, first_at_ms, last_at_ms, call, reason, task_id, field)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
                 ON CONFLICT (worker_id, kind) DO UPDATE SET
                     count = count + excluded.count,
                     last_at_ms = max(last_at_ms, excluded.last_at_ms),
                     call = excluded.call,
                     reason = excluded.reason,
                     task_id = excluded.task_id,
                     field = excluded.field",
                worker,
                kind,
                folded.count,
                first_at,
                last_at,
                folded.detail.call,
                reason,
                task,
                folded.detail.field
            )
            .execute(&mut *transaction)
            .await?;
        }
        transaction.commit().await?;
        Ok(())
    }

    pub async fn refusals(&self) -> Result<Vec<RefusalRow>, StoreError> {
        let refusals = async { refusals(&mut *self.reading.acquire().await?).await };
        refusals.await.map_err(StoreError::Read)
    }

    pub async fn mark_refusals_seen(&self, shown: &[ShownRefusals]) -> Result<bool, StoreError> {
        let mut transaction = self.begin_change().await?;
        let mut is_changed = false;
        for shown in shown {
            let kind = shown.kind.as_str();
            let count = i64::try_from(shown.count).unwrap_or(i64::MAX);
            let marked = query!(
                "UPDATE refusals SET seen_count = min(count, ?3)
                 WHERE worker_id = ?1 AND kind = ?2 AND seen_count < min(count, ?3)",
                shown.worker_id,
                kind,
                count
            )
            .execute(&mut *transaction)
            .await?;
            is_changed |= marked.rows_affected() > 0;
        }
        transaction.commit().await?;
        Ok(is_changed)
    }
}

pub async fn refusals(connection: &mut SqliteConnection) -> Result<Vec<RefusalRow>, sqlx::Error> {
    query!(
        r#"SELECT worker_id, workers.name AS worker,
               workers.removed_at_ms IS NOT NULL AS "is_removed!: bool", kind, count, seen_count,
               first_at_ms, last_at_ms, call, reason, task_id, field
           FROM refusals JOIN workers ON workers.id = refusals.worker_id"#
    )
    .try_map(|row| {
        Ok(RefusalRow {
            worker_id: row.worker_id,
            worker: row.worker,
            is_removed: row.is_removed,
            kind: kind(&row.kind)?,
            count: row.count.unsigned_abs(),
            first_at: time(row.first_at_ms)?,
            last_at: time(row.last_at_ms)?,
            is_seen: row.seen_count == row.count,
            call: row.call,
            reason: row
                .reason
                .and_then(|reason| RefusalReason::from_str_name(&reason)),
            task: row.task_id.map(TaskId),
            field: row.field,
        })
    })
    .fetch_all(connection)
    .await
}

fn kind(text: &str) -> Result<RefusalRowKind, sqlx::Error> {
    text.parse()
        .map_err(|error| sqlx::Error::Decode(Box::new(error)))
}

pub fn time(milliseconds: i64) -> Result<Timestamp, sqlx::Error> {
    Timestamp::from_millisecond(milliseconds).map_err(|error| sqlx::Error::Decode(error.into()))
}
