use brig_domain::{Alert, RefusalRowKind};
use jiff::Timestamp;
use sqlx::query;

use super::Store;
use super::moves::undecodable;
use super::tasks::time_of;
use crate::StoreError;
use crate::alerts::{Cause, Episode, Recorded, SILENT, STUCK, TOKEN_CHECK_FAILED};
use crate::silence::Silence;

impl Store {
    pub async fn causes_for_an_alert(
        &self,
        silence: &Silence<'_>,
        silent_after_minutes: u32,
    ) -> Result<Vec<Cause>, StoreError> {
        let mut causes = self
            .held_up_workers(silence, silent_after_minutes)
            .await
            .map_err(StoreError::Read)?;
        let failed = self.failed_token_checks().await;
        causes.extend(failed.map_err(StoreError::Read)?);
        Ok(causes)
    }

    async fn held_up_workers(
        &self,
        silence: &Silence<'_>,
        silent_after_minutes: u32,
    ) -> Result<Vec<Cause>, sqlx::Error> {
        let holders = query!(
            r#"SELECT claims.worker_id, workers.name, workers.last_check_in_at_ms,
                   tasks.title AS task_title,
                   (SELECT min(stuck_reasons.id) FROM stuck_reasons
                    WHERE claim_id = claims.id AND stuck_reasons.ended_at_ms IS NULL)
                       AS "stuck: i64",
                   claims.id IN (SELECT claim_id FROM claims_waiting_for_review)
                       AS "waits_for_review!: bool",
                   told_stuck.episode AS "told_stuck?", told_stuck.recorded_at_ms AS "told_stuck_at?",
                   told_silent.episode AS "told_silent?",
                   told_silent.recorded_at_ms AS "told_silent_at?"
               FROM claims JOIN workers ON workers.id = claims.worker_id
                   JOIN tasks ON tasks.id = claims.task_id
                   LEFT JOIN alerts AS told_stuck ON told_stuck.id =
                       (SELECT max(id) FROM alerts WHERE worker_id = claims.worker_id AND kind = ?1)
                   LEFT JOIN alerts AS told_silent ON told_silent.id =
                       (SELECT max(id) FROM alerts WHERE worker_id = claims.worker_id AND kind = ?2)
               WHERE claims.ended_at_ms IS NULL ORDER BY claims.id"#,
            STUCK,
            SILENT
        )
        .fetch_all(&self.pool)
        .await?;
        let mut causes = Vec::new();
        for holder in holders {
            let worker = || holder.name.parse().map_err(undecodable);
            if let Some(first_reason) = holder.stuck {
                causes.push(Cause {
                    worker: holder.worker_id,
                    episode: Episode::Stuck { first_reason },
                    last: recorded(holder.told_stuck, holder.told_stuck_at)?,
                    alert: Alert::WorkerStuck {
                        worker: worker()?,
                        task_title: holder.task_title.clone(),
                    },
                });
            }
            let is_silent = !holder.waits_for_review && silence.is_silent(holder.worker_id);
            let last_check_in = time_of(holder.last_check_in_at_ms)?;
            if let Some(last_check_in) = last_check_in.filter(|_| is_silent) {
                causes.push(Cause {
                    worker: holder.worker_id,
                    episode: Episode::Silent { last_check_in },
                    last: recorded(holder.told_silent, holder.told_silent_at)?,
                    alert: Alert::WorkerSilent {
                        worker: worker()?,
                        task_title: holder.task_title,
                        silent_after_minutes,
                    },
                });
            }
        }
        Ok(causes)
    }

    async fn failed_token_checks(&self) -> Result<Vec<Cause>, sqlx::Error> {
        let identity = RefusalRowKind::Identity.as_str();
        query!(
            r#"SELECT refusals.worker_id, workers.name, refusals.count, refusals.last_at_ms,
                   told.episode AS "told?", told.recorded_at_ms AS "told_at?"
               FROM refusals JOIN workers ON workers.id = refusals.worker_id
                   LEFT JOIN alerts AS told ON told.id =
                       (SELECT max(id) FROM alerts
                        WHERE worker_id = refusals.worker_id AND kind = ?1)
               WHERE refusals.kind = ?2 AND workers.removed_at_ms IS NULL
               ORDER BY refusals.worker_id"#,
            TOKEN_CHECK_FAILED,
            identity
        )
        .try_map(|row| {
            Ok(Cause {
                worker: row.worker_id,
                episode: Episode::TokenCheckFailed {
                    count: row.count,
                    last_at: Timestamp::from_millisecond(row.last_at_ms)
                        .map_err(|error| sqlx::Error::Decode(error.into()))?,
                },
                last: recorded(row.told, row.told_at)?,
                alert: Alert::TokenCheckFailed {
                    worker: row.name.parse().map_err(undecodable)?,
                },
            })
        })
        .fetch_all(&self.pool)
        .await
    }

    pub async fn record_alert(&self, cause: &Cause, at: Timestamp) -> Result<(), StoreError> {
        let (kind, episode) = cause.episode.kind_and_number();
        let at = at.as_millisecond();
        query!(
            "INSERT INTO alerts (worker_id, kind, episode, recorded_at_ms) VALUES (?1, ?2, ?3, ?4)",
            cause.worker,
            kind,
            episode,
            at
        )
        .execute(&self.pool)
        .await?;
        Ok(())
    }
}

fn recorded(number: Option<i64>, at_ms: Option<i64>) -> Result<Option<Recorded>, sqlx::Error> {
    let recorded = number.zip(time_of(at_ms)?);
    Ok(recorded.map(|(number, at)| Recorded { number, at }))
}
