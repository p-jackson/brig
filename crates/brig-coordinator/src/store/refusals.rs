use brig_domain::{RefusalRowKind, TaskId};
use brig_proto::worker::RefusalReason;
use jiff::Timestamp;
use sqlx::query;

use super::Store;
use crate::refusals::Unwritten;
use crate::{RefusalRow, StoreError};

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
        query!(
            "SELECT workers.name AS worker, kind, count, seen_count, first_at_ms, last_at_ms,
                 call, reason, task_id, field
             FROM refusals JOIN workers ON workers.id = refusals.worker_id
             ORDER BY workers.name"
        )
        .try_map(|row| {
            Ok(RefusalRow {
                worker: row.worker,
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
        .fetch_all(&self.pool)
        .await
        .map_err(StoreError::Read)
    }

    pub async fn kinds_of_rows_not_seen(&self) -> Result<Vec<RefusalRowKind>, StoreError> {
        query!("SELECT kind FROM refusals WHERE seen_count < count")
            .try_map(|row| kind(&row.kind))
            .fetch_all(&self.pool)
            .await
            .map_err(StoreError::Read)
    }
}

fn kind(text: &str) -> Result<RefusalRowKind, sqlx::Error> {
    text.parse()
        .map_err(|error| sqlx::Error::Decode(Box::new(error)))
}

fn time(milliseconds: i64) -> Result<Timestamp, sqlx::Error> {
    Timestamp::from_millisecond(milliseconds).map_err(|error| sqlx::Error::Decode(error.into()))
}
