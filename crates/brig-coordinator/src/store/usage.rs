use std::collections::{BTreeMap, HashSet};
use std::time::Duration;

use brig_domain::{Usage, UsageFilter, UsageRow};
use jiff::Timestamp;
use sqlx::sqlite::SqliteConnection;
use sqlx::types::Json;
use sqlx::{query, query_scalar};

use super::Store;
use super::refusals::time;
use crate::{DroppedUsage, RecordedUsage, StoreError};

const HOUR: Duration = Duration::from_hours(1);
const ROWS_OF_A_PAGE: i64 = 1_000;
const ROWS_OF_A_CHANGE: usize = 100;
const OVER_THE_HOURS_ROWS: &str = "usage_rows_per_hour";

impl Store {
    pub async fn add_usage(
        &self,
        worker: i64,
        usage: &Usage,
        arrived_at: Timestamp,
        most_in_an_hour: u32,
    ) -> Result<Vec<&'static str>, StoreError> {
        let mut dropped = usage.dropped.clone();
        let new = self.not_kept_yet(worker, &usage.rows).await?;
        let taken = self.rows_in_the_last_hour(worker, arrived_at).await?;
        let left = u64::from(most_in_an_hour).saturating_sub(taken);
        let left = usize::try_from(left).unwrap_or(usize::MAX).min(new.len());
        let (new, over) = new.split_at(left);
        if !over.is_empty() {
            dropped.insert(OVER_THE_HOURS_ROWS, over.len() as u64);
        }
        let mut kept = 0;
        let added = async {
            for rows in new.chunks(ROWS_OF_A_CHANGE) {
                self.add_rows(worker, rows, arrived_at).await?;
                kept += rows.len();
            }
            self.count_dropped(worker, &dropped, arrived_at).await
        };
        let added = added.await;
        if added.is_err() {
            tracing::error!(
                worker,
                lost = new.len() - kept,
                not_counted = dropped.values().sum::<u64>(),
                "a Worker's export was cut off: some of its requests are in no row and no count"
            );
        }
        added
    }

    async fn add_rows(
        &self,
        worker: i64,
        rows: &[&UsageRow],
        arrived_at: Timestamp,
    ) -> Result<(), StoreError> {
        let mut transaction = self.begin_change().await?;
        for row in rows {
            add_row(&mut transaction, worker, row, arrived_at).await?;
        }
        transaction.commit().await?;
        Ok(())
    }

    async fn count_dropped(
        &self,
        worker: i64,
        dropped: &BTreeMap<&'static str, u64>,
        arrived_at: Timestamp,
    ) -> Result<Vec<&'static str>, StoreError> {
        if dropped.is_empty() {
            return Ok(Vec::new());
        }
        let mut transaction = self.begin_change().await?;
        let at = arrived_at.as_millisecond();
        let mut first_to_fail = Vec::new();
        for (&failed, &count) in dropped {
            let count = i64::try_from(count).unwrap_or(i64::MAX);
            let total = query_scalar!(
                "INSERT INTO dropped_usage (worker_id, failed, count, first_at_ms, last_at_ms)
                 VALUES (?1, ?2, ?3, ?4, ?4)
                 ON CONFLICT (worker_id, failed) DO UPDATE SET
                     count = count + excluded.count,
                     last_at_ms = max(last_at_ms, excluded.last_at_ms)
                 RETURNING count",
                worker,
                failed,
                count,
                at
            )
            .fetch_one(&mut *transaction)
            .await?;
            if total == count {
                first_to_fail.push(failed);
            }
        }
        transaction.commit().await?;
        Ok(first_to_fail)
    }

    async fn not_kept_yet<'a>(
        &self,
        worker: i64,
        rows: &'a [UsageRow],
    ) -> Result<Vec<&'a UsageRow>, StoreError> {
        let ids = Json(rows.iter().map(|row| &row.request_id).collect::<Vec<_>>());
        let kept = query_scalar!(
            "SELECT request_id FROM usage_rows
             WHERE worker_id = ?1 AND request_id IN (SELECT value FROM json_each(?2))",
            worker,
            ids
        )
        .fetch_all(&self.reading)
        .await
        .map_err(StoreError::Read)?;
        let mut known: HashSet<_> = kept.iter().map(String::as_str).collect();
        let rows = rows.iter();
        Ok(rows.filter(|row| known.insert(&row.request_id)).collect())
    }

    async fn rows_in_the_last_hour(&self, worker: i64, now: Timestamp) -> Result<u64, StoreError> {
        let an_hour_ago = now
            .saturating_sub(HOUR)
            .map_or(0, Timestamp::as_millisecond);
        let now = now.as_millisecond();
        query_scalar!(
            r#"SELECT count(*) AS "rows: u64" FROM usage_rows
               WHERE worker_id = ?1 AND arrived_at_ms > ?2 AND arrived_at_ms <= ?3"#,
            worker,
            an_hour_ago,
            now
        )
        .fetch_one(&self.reading)
        .await
        .map_err(StoreError::Read)
    }

    pub async fn usage(&self, filter: &UsageFilter) -> Result<Vec<RecordedUsage>, StoreError> {
        let after = filter.after.unwrap_or(0);
        let since = filter.since.map(Timestamp::as_millisecond);
        let until = filter.until.map(Timestamp::as_millisecond);
        query!(
            r#"SELECT usage_rows.id, worker_id, workers.name AS worker, requested_at_ms,
                   arrived_at_ms, session_id, request_id, model, effort, speed, source, skill_name,
                   agent_name, input_tokens AS "input_tokens: u32",
                   output_tokens AS "output_tokens: u32",
                   cache_read_tokens AS "cache_read_tokens: u32",
                   cache_write_tokens AS "cache_write_tokens: u32", duration_ms AS "duration_ms: u32",
                   estimate_usd_micros AS "estimate_usd_micros: u32"
               FROM usage_rows JOIN workers ON workers.id = worker_id
               WHERE usage_rows.id > ?1
                   AND (?2 IS NULL OR requested_at_ms >= ?2)
                   AND (?3 IS NULL OR requested_at_ms < ?3)
               ORDER BY usage_rows.id LIMIT ?4"#,
            after,
            since,
            until,
            ROWS_OF_A_PAGE
        )
        .try_map(|row| {
            Ok(RecordedUsage {
                id: row.id,
                worker_id: row.worker_id,
                worker: row.worker,
                arrived_at: time(row.arrived_at_ms)?,
                row: UsageRow {
                    requested_at: time(row.requested_at_ms)?,
                    session_id: row.session_id,
                    request_id: row.request_id,
                    model: row.model,
                    effort: row.effort,
                    speed: row.speed,
                    source: row.source,
                    skill_name: row.skill_name,
                    agent_name: row.agent_name,
                    input_tokens: row.input_tokens,
                    output_tokens: row.output_tokens,
                    cache_read_tokens: row.cache_read_tokens,
                    cache_write_tokens: row.cache_write_tokens,
                    duration_ms: row.duration_ms,
                    estimate_usd_micros: row.estimate_usd_micros,
                },
            })
        })
        .fetch_all(&self.reading)
        .await
        .map_err(StoreError::Read)
    }

    pub async fn dropped_usage(
        &self,
        filter: &UsageFilter,
    ) -> Result<Vec<DroppedUsage>, StoreError> {
        let since = filter.since.map(Timestamp::as_millisecond);
        query!(
            "SELECT worker_id, workers.name AS worker, failed, count, first_at_ms, last_at_ms
             FROM dropped_usage JOIN workers ON workers.id = worker_id
             WHERE ?1 IS NULL OR last_at_ms >= ?1
             ORDER BY worker_id, failed",
            since
        )
        .try_map(|row| {
            Ok(DroppedUsage {
                worker_id: row.worker_id,
                worker: row.worker,
                failed: row.failed,
                count: row.count.unsigned_abs(),
                first_at: time(row.first_at_ms)?,
                last_at: time(row.last_at_ms)?,
            })
        })
        .fetch_all(&self.reading)
        .await
        .map_err(StoreError::Read)
    }
}

async fn add_row(
    connection: &mut SqliteConnection,
    worker: i64,
    row: &UsageRow,
    arrived_at: Timestamp,
) -> Result<(), sqlx::Error> {
    let requested_at = row.requested_at.as_millisecond();
    let arrived_at = arrived_at.as_millisecond();
    query!(
        "INSERT INTO usage_rows
             (worker_id, requested_at_ms, arrived_at_ms, session_id, request_id, model, effort,
              speed, source, skill_name, agent_name, input_tokens, output_tokens,
              cache_read_tokens, cache_write_tokens, duration_ms, estimate_usd_micros)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17)
         ON CONFLICT (worker_id, request_id) DO NOTHING",
        worker,
        requested_at,
        arrived_at,
        row.session_id,
        row.request_id,
        row.model,
        row.effort,
        row.speed,
        row.source,
        row.skill_name,
        row.agent_name,
        row.input_tokens,
        row.output_tokens,
        row.cache_read_tokens,
        row.cache_write_tokens,
        row.duration_ms,
        row.estimate_usd_micros
    )
    .execute(connection)
    .await?;
    Ok(())
}
