use std::error::Error;

use brig_domain::{
    AttachmentId, BuiltChange, CommitId, Move, MoveValues, NewMove, PlannedChange, Stage, TaskId,
    TaskKind,
};
use brig_proto::worker::{self, Refusal, RefusalReason};
use jiff::Timestamp;
use sqlx::sqlite::SqliteConnection;
use sqlx::types::Json;
use sqlx::{query, query_scalar};

use super::Store;
use super::attachments::readable_attachment;
use super::claims::{Held, end_claim, holding};
use super::implementing::base_of;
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
        if last.as_ref().is_some_and(|last| made.repeats(last)) {
            call.transaction.commit().await?;
            return Ok(());
        }
        let held = holding(call.held.as_ref(), made.task)?;
        check(&mut call.transaction, held, last.as_ref(), made).await?;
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

pub async fn check(
    connection: &mut SqliteConnection,
    held: &Held,
    last: Option<&NewMove>,
    made: &NewMove,
) -> Result<Option<CommitId>, WorkerCallError> {
    let refused_about_the_task = |error: WorkerCallError| error.about(held.task);
    let attachment = readable_attachment(connection, held, made.attachment)
        .await
        .map_err(refused_about_the_task)?;
    if !held.is_start_confirmed {
        let refused = RefusalReason::StartNotConfirmed.into();
        return Err(refused_about_the_task(refused));
    }
    let accepted_next = accepted_after(held, last.map(NewMove::kind));
    let refused = if !accepted_next.contains(&made.kind()) {
        Some(RefusalReason::MoveOutOfOrder)
    } else if !is_of_claim(connection, attachment.id, held.claim).await? {
        Some(RefusalReason::AttachmentOfAnotherClaim)
    } else if attachment.label != made.kind().rests_on() {
        Some(RefusalReason::AttachmentLabel)
    } else if is_used(connection, attachment.id).await? {
        Some(RefusalReason::AttachmentUsed)
    } else {
        None
    };
    let allowed = match (refused, &made.values) {
        (Some(reason), _) => Err(reason.into()),
        (None, MoveValues::Implement(built)) => {
            base_of(connection, held.claim, built).await?.map(Some)
        }
        (None, MoveValues::Plan(_) | MoveValues::Report) => {
            for_its_changes(held, made).map_or(Ok(None), Err)
        }
    };
    allowed.map_err(|refusal: Refusal| {
        let accepted_next = accepted_next.iter().copied().map(worker::Move::from);
        refused_about_the_task(refusal.accepting(accepted_next).into())
    })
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

pub async fn last_move(
    connection: &mut SqliteConnection,
    worker: i64,
    task: TaskId,
) -> Result<Option<NewMove>, sqlx::Error> {
    query!(
        r#"SELECT moves.kind, move_attachments.attachment_id, moves.change_key, moves.base,
             moves.head,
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
        let kind = row.kind.parse().map_err(undecodable)?;
        let changes = row.planned_changes.map(|Json(changes)| changes);
        Ok(NewMove {
            task,
            values: match kind {
                Move::Plan => MoveValues::Plan(changes.unwrap_or_default()),
                Move::Report => MoveValues::Report,
                Move::Implement => MoveValues::Implement(BuiltChange {
                    change: row
                        .change_key
                        .unwrap_or_default()
                        .try_into()
                        .map_err(undecodable)?,
                    base: row
                        .base
                        .map(|base| base.parse().map_err(undecodable))
                        .transpose()?,
                    head: row.head.unwrap_or_default().parse().map_err(undecodable)?,
                }),
            },
            attachment: AttachmentId(row.attachment_id),
        })
    })
    .fetch_optional(connection)
    .await
}

pub fn undecodable(error: impl Error + Send + Sync + 'static) -> sqlx::Error {
    sqlx::Error::Decode(Box::new(error))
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

pub async fn insert(
    connection: &mut SqliteConnection,
    made: &NewMove,
    claim: i64,
    at: Timestamp,
) -> Result<i64, sqlx::Error> {
    let built = match &made.values {
        MoveValues::Implement(built) => Some(built),
        MoveValues::Plan(_) | MoveValues::Report => None,
    };
    let change = built.map(|built| built.change.as_str());
    let base = built.and_then(|built| built.base.as_ref().map(CommitId::as_str));
    let head = built.map(|built| built.head.as_str());
    let kind = made.kind().as_str();
    let changes = made.changes();
    let changes = (!changes.is_empty()).then_some(Json(changes));
    let at = at.as_millisecond();
    let id = query!(
        "INSERT INTO moves
             (claim_id, kind, accepted_at_ms, planned_changes, change_key, base, head)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        claim,
        kind,
        at,
        changes,
        change,
        base,
        head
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
    Ok(id)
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
