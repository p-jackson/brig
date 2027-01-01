use brig_domain::{AttachmentId, ClaimId, NewStuckReason, TaskId};
use brig_proto::worker::RefusalReason;
use jiff::Timestamp;
use sqlx::sqlite::SqliteConnection;
use sqlx::{query, query_scalar};

use super::Store;
use super::claims::holding;
use super::decisions::{approved, sent_back};
use super::tasks::time_of;
use crate::StuckReason;
use crate::claims::{ClaimEnd, LostTask, WorkerCallError};
use crate::waiting::{StuckEnd, Waited};

const MOST_REASONS_OF_A_CLAIM: i64 = 100;

impl Store {
    pub async fn say_stuck(
        &self,
        worker: i64,
        stuck: &NewStuckReason,
        at: Timestamp,
    ) -> Result<(), WorkerCallError> {
        let mut call = self.begin_call_about(stuck.task, worker, at).await?;
        let claim = holding(call.held.as_ref(), stuck.task)?.claim;
        let last = query_scalar!(
            "SELECT text FROM stuck_reasons WHERE claim_id = ?1 AND ended_at_ms IS NULL
             ORDER BY id DESC LIMIT 1",
            claim
        )
        .fetch_optional(&mut *call.transaction)
        .await?;
        if last.as_ref() != Some(&stuck.text) {
            let count = query_scalar!(
                "SELECT count(*) FROM stuck_reasons WHERE claim_id = ?1",
                claim
            )
            .fetch_one(&mut *call.transaction)
            .await?;
            if count >= MOST_REASONS_OF_A_CLAIM {
                let refused = WorkerCallError::from(RefusalReason::TooManyStuckReasons);
                return Err(refused.about(stuck.task));
            }
            let at = at.as_millisecond();
            query!(
                "INSERT INTO stuck_reasons (claim_id, text, said_at_ms) VALUES (?1, ?2, ?3)",
                claim,
                stuck.text,
                at
            )
            .execute(&mut *call.transaction)
            .await?;
        }
        call.transaction.commit().await?;
        Ok(())
    }

    pub async fn resume(
        &self,
        worker: i64,
        task: TaskId,
        at: Timestamp,
    ) -> Result<(), WorkerCallError> {
        let mut call = self.begin_call_about(task, worker, at).await?;
        let claim = holding(call.held.as_ref(), task)?.claim;
        end_being_stuck(&mut call.transaction, claim, StuckEnd::Worker, at).await?;
        call.transaction.commit().await?;
        Ok(())
    }

    pub async fn waiting_claim(
        &self,
        worker: i64,
        task: TaskId,
        at: Timestamp,
    ) -> Result<Option<i64>, WorkerCallError> {
        let mut call = self.begin_call_about(task, worker, at).await?;
        let held = holding(call.held.as_ref(), task)?;
        let sent_back = sent_back(&mut call.transaction, held.claim).await?;
        let is_sent_back = sent_back.is_some_and(|sent_back| !sent_back.is_taken_up);
        let is_approved = approved(&mut call.transaction, held.claim).await?.is_some();
        let is_waiting = held.is_stuck || held.waits_for_review || is_sent_back || is_approved;
        let waiting = is_waiting.then_some(held.claim);
        call.transaction.commit().await?;
        Ok(waiting)
    }

    pub async fn end_of_wait(&self, id: i64) -> Result<Option<Waited>, WorkerCallError> {
        let claim = query!(
            r#"SELECT claims.task_id, tasks.title, claims.lost_as AS "lost_as: ClaimEnd",
                   EXISTS (SELECT 1 FROM claims_waiting_for_review WHERE claim_id = claims.id)
                       OR claims.ended_at_ms IS NULL AND EXISTS
                           (SELECT 1 FROM stuck_reasons
                            WHERE claim_id = claims.id AND stuck_reasons.ended_at_ms IS NULL)
                       AS "is_waiting!: bool",
                   (SELECT min(id) FROM attachments
                    WHERE task_id = claims.task_id AND claim_id IS NULL
                        AND id NOT IN (SELECT attachment_id FROM attachment_reads
                                       WHERE attachment_reads.claim_id = claims.id))
                       AS "unread: i64",
                   (SELECT feedback_id FROM claims_sent_back
                    WHERE claim_id = claims.id AND is_standing) AS "feedback: i64",
                   EXISTS (SELECT 1 FROM claims_sent_back JOIN attachment_reads
                               ON attachment_reads.attachment_id = feedback_id
                                   AND attachment_reads.claim_id = claims_sent_back.claim_id
                           WHERE claims_sent_back.claim_id = claims.id)
                       AS "is_feedback_read!: bool"
               FROM claims JOIN tasks ON tasks.id = claims.task_id WHERE claims.id = ?1"#,
            id
        )
        .fetch_one(&self.reading)
        .await?;
        if let Some(end) = claim.lost_as {
            let (id, title) = (TaskId(claim.task_id), claim.title);
            return Err(WorkerCallError::NoLongerHeld(LostTask { id, title, end }));
        }
        let feedback = claim.feedback.map(AttachmentId);
        if let Some(feedback) = feedback.filter(|_| !(claim.is_waiting && claim.is_feedback_read)) {
            return Ok(Some(Waited::SentBack(feedback)));
        }
        if !claim.is_waiting {
            let mut connection = self.reading.acquire().await?;
            let approved = approved(&mut connection, id).await?;
            return Ok(Some(approved.map_or(Waited::NotWaiting, Waited::Approved)));
        }
        let unread = claim.unread.map(AttachmentId);
        Ok(unread.map(Waited::AttachmentAdded))
    }
}

pub async fn end_being_stuck(
    connection: &mut SqliteConnection,
    claim: i64,
    by: StuckEnd,
    at: Timestamp,
) -> Result<(), sqlx::Error> {
    let at = at.as_millisecond();
    query!(
        "UPDATE stuck_reasons SET ended_at_ms = ?1, ended_by = ?2
         WHERE claim_id = ?3 AND ended_at_ms IS NULL",
        at,
        by,
        claim
    )
    .execute(connection)
    .await?;
    Ok(())
}

pub async fn stuck_reasons(
    connection: &mut SqliteConnection,
    task: TaskId,
) -> Result<Vec<StuckReason>, sqlx::Error> {
    query!(
        r#"SELECT stuck_reasons.id AS "id!", stuck_reasons.claim_id, workers.name AS worker, stuck_reasons.text,
               stuck_reasons.said_at_ms, stuck_reasons.ended_at_ms,
               stuck_reasons.ended_by AS "ended_by: StuckEnd",
               claims.start_confirmed_at_ms IS NULL
                   OR stuck_reasons.said_at_ms < claims.start_confirmed_at_ms
                   AS "is_before_start!: bool"
           FROM stuck_reasons JOIN claims ON claims.id = stuck_reasons.claim_id
               JOIN workers ON workers.id = claims.worker_id
           WHERE claims.task_id = ?1 ORDER BY stuck_reasons.id"#,
        task.0
    )
    .try_map(|row| {
        Ok(StuckReason {
            id: row.id,
            claim: ClaimId(row.claim_id),
            worker: row.worker,
            at: Timestamp::from_millisecond(row.said_at_ms)
                .map_err(|error| sqlx::Error::Decode(error.into()))?,
            text: row.text,
            ended_at: time_of(row.ended_at_ms)?,
            ended_by: row.ended_by,
            is_before_start: row.is_before_start,
        })
    })
    .fetch_all(connection)
    .await
}
