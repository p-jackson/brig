use brig_domain::{
    AttachmentId, Move, MoveValues, NewMove, PlannedChange, Stage, TaskId, TaskKind,
};
use brig_proto::worker::{self, Refusal, RefusalReason};
use jiff::Timestamp;
use sqlx::sqlite::SqliteConnection;
use sqlx::types::Json;
use sqlx::{query, query_scalar};

use super::Store;
use super::attachments::readable_attachment;
use super::claims::{Held, end_claim, holding};
use super::stuck::end_being_stuck;
use super::task_changes::insert_changes;
use crate::claims::WorkerCallError;

impl Store {
    pub async fn make_move(
        &self,
        worker: i64,
        made: &NewMove,
        at: Timestamp,
    ) -> Result<(), WorkerCallError> {
        let mut call = self.begin_call_about(made.task, worker, at).await?;
        let last = last_move(&mut call.transaction, worker, made.task).await?;
        if last.as_ref() == Some(made) {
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
        let accepted_next = accepted_after(held, last.map(|last| last.kind()));
        let refused = if !accepted_next.contains(&made.kind()) {
            Some(RefusalReason::MoveOutOfOrder)
        } else if !is_of_claim(&mut call.transaction, attachment.id, held.claim).await? {
            Some(RefusalReason::AttachmentOfAnotherClaim)
        } else if attachment.label != made.kind().rests_on() {
            Some(RefusalReason::AttachmentLabel)
        } else if is_used(&mut call.transaction, attachment.id).await? {
            Some(RefusalReason::AttachmentUsed)
        } else {
            None
        };
        let refused = refused
            .map(Refusal::from)
            .or_else(|| for_its_changes(held, made));
        if let Some(refusal) = refused {
            let accepted_next = accepted_next.iter().copied().map(worker::Move::from);
            let refused = refusal.accepting(accepted_next).into();
            return Err(refused_about_the_task(refused));
        }
        insert(&mut call.transaction, made, held.claim, at).await?;
        insert_changes(&mut call.transaction, held.claim, made.changes()).await?;
        end_being_stuck(&mut call.transaction, held.claim, at).await?;
        if Stage::after(held.kind, Some(made.kind())).is_none() {
            complete(&mut call.transaction, made.task, at).await?;
        }
        call.transaction.commit().await?;
        Ok(())
    }
}

fn accepted_after(held: &Held, last: Option<Move>) -> &'static [Move] {
    let stage = Stage::after(held.kind, last);
    stage.map_or(&[], |stage| stage.accepted_next(held.kind))
}

pub async fn accepted_next(
    connection: &mut SqliteConnection,
    worker: i64,
    held: &Held,
) -> Result<&'static [Move], sqlx::Error> {
    let last = last_move(connection, worker, held.task).await?;
    Ok(accepted_after(held, last.map(|last| last.kind())))
}

fn for_its_changes(held: &Held, made: &NewMove) -> Option<Refusal> {
    if made.task_kind() != held.kind {
        let reason = match held.kind {
            TaskKind::PullRequest => RefusalReason::NoChanges,
            TaskKind::Report => RefusalReason::ChangesNotTaken,
        };
        return Some(Refusal::from(reason).naming("changes"));
    }
    let minimum = held.minimum_risk?;
    let mut changes = made.changes().iter();
    let below = changes.find(|change| change.values.risk_level < minimum)?;
    let refusal = Refusal::from(RefusalReason::RiskBelowMinimum);
    Some(refusal.of_change(below.key.as_str()))
}

async fn last_move(
    connection: &mut SqliteConnection,
    worker: i64,
    task: TaskId,
) -> Result<Option<NewMove>, sqlx::Error> {
    query!(
        r#"SELECT moves.kind, move_attachments.attachment_id,
             moves.planned_changes AS "planned_changes: Json<Vec<PlannedChange>>"
         FROM moves JOIN move_attachments ON move_attachments.move_id = moves.id
             JOIN claims ON claims.id = moves.claim_id
         WHERE claims.id = (SELECT max(id) FROM claims WHERE worker_id = ?1 AND task_id = ?2)
             AND claims.lost_as IS NULL
         ORDER BY moves.id DESC LIMIT 1"#,
        worker,
        task.0
    )
    .try_map(|row| {
        let kind = row.kind.parse();
        let changes = row.planned_changes.map(|Json(changes)| changes);
        Ok(NewMove {
            task,
            values: match kind.map_err(|error| sqlx::Error::Decode(Box::new(error)))? {
                Move::Plan => MoveValues::Plan(changes.unwrap_or_default()),
                Move::Report => MoveValues::Report,
            },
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
    made: &NewMove,
    claim: i64,
    at: Timestamp,
) -> Result<(), sqlx::Error> {
    let kind = made.kind().as_str();
    let changes = made.changes();
    let changes = (!changes.is_empty()).then_some(Json(changes));
    let at = at.as_millisecond();
    let id = query!(
        "INSERT INTO moves (claim_id, kind, accepted_at_ms, planned_changes)
         VALUES (?1, ?2, ?3, ?4)",
        claim,
        kind,
        at,
        changes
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
