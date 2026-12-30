use brig_domain::{AttachmentId, NewMove, Stage, TaskId};
use brig_proto::worker::{Move, Refusal, RefusalReason};
use jiff::Timestamp;
use sqlx::sqlite::SqliteConnection;
use sqlx::{query, query_scalar};

use super::Store;
use super::attachments::readable_attachment;
use super::claims::{end_claim, holding};
use super::stuck::end_being_stuck;
use crate::claims::WorkerCallError;

impl Store {
    pub async fn make_move(
        &self,
        worker: i64,
        made: NewMove,
        at: Timestamp,
    ) -> Result<(), WorkerCallError> {
        let mut call = self.begin_call_about(made.task, worker, at).await?;
        let last = last_move(&mut call.transaction, worker, made.task).await?;
        if last == Some(made) {
            call.transaction.commit().await?;
            return Ok(());
        }
        let held = holding(call.held.as_ref(), made.task)?;
        let refused_about_the_task = |error: WorkerCallError| error.about(held.task);
        let attachment = readable_attachment(&mut call.transaction, held, made.attachment)
            .await
            .map_err(refused_about_the_task)?;
        if !held.is_start_confirmed {
            let refused = RefusalReason::StartNotConfirmed.into();
            return Err(refused_about_the_task(refused));
        }
        let stage = Stage::after(last.map(|last| last.kind));
        let accepted_next = stage.map_or(&[][..], |stage| stage.accepted_next(held.kind));
        let refused = if !accepted_next.contains(&made.kind) {
            Some(RefusalReason::MoveOutOfOrder)
        } else if !is_of_claim(&mut call.transaction, attachment.id, held.claim).await? {
            Some(RefusalReason::AttachmentOfAnotherClaim)
        } else if attachment.label != made.kind.rests_on() {
            Some(RefusalReason::AttachmentLabel)
        } else if is_used(&mut call.transaction, attachment.id).await? {
            Some(RefusalReason::AttachmentUsed)
        } else {
            None
        };
        if let Some(reason) = refused {
            let accepted_next = accepted_next.iter().copied().map(Move::from);
            let refused = Refusal::from(reason).accepting(accepted_next).into();
            return Err(refused_about_the_task(refused));
        }
        insert(&mut call.transaction, made, held.claim, at).await?;
        end_being_stuck(&mut call.transaction, held.claim, at).await?;
        if Stage::after(Some(made.kind)).is_none() {
            complete(&mut call.transaction, made.task, at).await?;
        }
        call.transaction.commit().await?;
        Ok(())
    }
}

async fn last_move(
    connection: &mut SqliteConnection,
    worker: i64,
    task: TaskId,
) -> Result<Option<NewMove>, sqlx::Error> {
    query!(
        "SELECT moves.kind, move_attachments.attachment_id
         FROM moves JOIN move_attachments ON move_attachments.move_id = moves.id
             JOIN claims ON claims.id = moves.claim_id
         WHERE claims.id = (SELECT max(id) FROM claims WHERE worker_id = ?1 AND task_id = ?2)
             AND claims.lost_as IS NULL
         ORDER BY moves.id DESC LIMIT 1",
        worker,
        task.0
    )
    .try_map(|row| {
        let kind = row.kind.parse();
        Ok(NewMove {
            task,
            kind: kind.map_err(|error| sqlx::Error::Decode(Box::new(error)))?,
            attachment: AttachmentId(row.attachment_id),
        })
    })
    .fetch_optional(connection)
    .await
}

async fn is_of_claim(
    connection: &mut SqliteConnection,
    attachment: AttachmentId,
    claim: i64,
) -> Result<bool, sqlx::Error> {
    query_scalar!(
        r#"SELECT EXISTS (SELECT 1 FROM attachments WHERE id = ?1 AND claim_id = ?2)
               AS "exists!: bool""#,
        attachment.0,
        claim
    )
    .fetch_one(connection)
    .await
}

async fn is_used(
    connection: &mut SqliteConnection,
    attachment: AttachmentId,
) -> Result<bool, sqlx::Error> {
    query_scalar!(
        r#"SELECT EXISTS (SELECT 1 FROM move_attachments WHERE attachment_id = ?1)
               AS "exists!: bool""#,
        attachment.0
    )
    .fetch_one(connection)
    .await
}

async fn insert(
    connection: &mut SqliteConnection,
    made: NewMove,
    claim: i64,
    at: Timestamp,
) -> Result<(), sqlx::Error> {
    let kind = made.kind.as_str();
    let at = at.as_millisecond();
    let id = query!(
        "INSERT INTO moves (claim_id, kind, accepted_at_ms) VALUES (?1, ?2, ?3)",
        claim,
        kind,
        at
    )
    .execute(&mut *connection)
    .await?
    .last_insert_rowid();
    query!(
        "INSERT INTO move_attachments (attachment_id, move_id) VALUES (?1, ?2)",
        made.attachment.0,
        id
    )
    .execute(connection)
    .await?;
    Ok(())
}

async fn complete(
    connection: &mut SqliteConnection,
    task: TaskId,
    at: Timestamp,
) -> Result<(), sqlx::Error> {
    let at_ms = at.as_millisecond();
    query!(
        "UPDATE tasks SET completed_at_ms = ?1 WHERE id = ?2",
        at_ms,
        task.0
    )
    .execute(&mut *connection)
    .await?;
    end_claim(connection, task, None, at).await
}
