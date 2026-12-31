use brig_domain::{AddedValues, ChangeKey, ChangeValues, NewDeclaration, PlannedChange, TaskId};
use brig_proto::worker::{Move, Refusal, RefusalReason};
use jiff::Timestamp;
use sqlx::sqlite::SqliteConnection;
use sqlx::types::Json;
use sqlx::{query, query_scalar};

use super::Store;
use super::claims::holding;
use super::moves::accepted_next;
use crate::TaskChange;
use crate::claims::WorkerCallError;

impl Store {
    pub async fn declare(
        &self,
        worker: i64,
        declaration: &NewDeclaration,
        at: Timestamp,
    ) -> Result<ChangeValues, WorkerCallError> {
        let task = declaration.task;
        let mut call = self.begin_call_about(task, worker, at).await?;
        let held = holding(call.held.as_ref(), task)?;
        let refused = |refusal: Refusal| WorkerCallError::from(refusal).about(task);
        if !held.is_start_confirmed {
            return Err(refused(RefusalReason::StartNotConfirmed.into()));
        }
        let (claim, key) = (held.claim, &declaration.change);
        let Some(before) = values(&mut call.transaction, claim, key).await? else {
            let accepted_next = accepted_next(&mut call.transaction, worker, held).await?;
            let refusal = Refusal::from(RefusalReason::NoSuchChange).naming("change");
            let accepted_next = accepted_next.iter().copied().map(Move::from);
            return Err(refused(refusal.accepting(accepted_next)));
        };
        if is_last(&mut call.transaction, claim, declaration).await? {
            call.transaction.commit().await?;
            return Ok(before);
        }
        let after = before.with(&declaration.added);
        let after = after.map_err(|reason| refused(reason.into()))?;
        let (key, at) = (key.as_str(), at.as_millisecond());
        let (declared, added) = (Json(&after), Json(&declaration.added));
        query!(
            "UPDATE changes SET declared = ?1 WHERE claim_id = ?2 AND key = ?3",
            declared,
            claim,
            key
        )
        .execute(&mut *call.transaction)
        .await?;
        query!(
            "INSERT INTO declarations (claim_id, change_key, added, accepted_at_ms)
             VALUES (?1, ?2, ?3, ?4)",
            claim,
            key,
            added,
            at
        )
        .execute(&mut *call.transaction)
        .await?;
        call.transaction.commit().await?;
        Ok(after)
    }
}

async fn is_last(
    connection: &mut SqliteConnection,
    claim: i64,
    declaration: &NewDeclaration,
) -> Result<bool, sqlx::Error> {
    let last = query!(
        r#"SELECT change_key, added AS "added: Json<AddedValues>" FROM declarations
           WHERE claim_id = ?1 ORDER BY id DESC LIMIT 1"#,
        claim
    )
    .fetch_optional(connection)
    .await?;
    Ok(last.is_some_and(|last| {
        last.change_key == declaration.change.as_str() && last.added.0 == declaration.added
    }))
}

async fn values(
    connection: &mut SqliteConnection,
    claim: i64,
    key: &ChangeKey,
) -> Result<Option<ChangeValues>, sqlx::Error> {
    let key = key.as_str();
    let declared = query_scalar!(
        r#"SELECT declared AS "declared: Json<ChangeValues>" FROM changes
           WHERE claim_id = ?1 AND key = ?2"#,
        claim,
        key
    )
    .fetch_optional(connection)
    .await?;
    Ok(declared.map(|Json(values)| values))
}

pub async fn has_change(
    connection: &mut SqliteConnection,
    claim: i64,
    key: &ChangeKey,
) -> Result<bool, sqlx::Error> {
    Ok(values(connection, claim, key).await?.is_some())
}

pub async fn insert_changes(
    connection: &mut SqliteConnection,
    claim: i64,
    changes: &[PlannedChange],
) -> Result<(), sqlx::Error> {
    for (position, change) in (1_i64..).zip(changes) {
        let (key, declared) = (change.key.as_str(), Json(&change.values));
        query!(
            "INSERT INTO changes (claim_id, key, position, declared) VALUES (?1, ?2, ?3, ?4)",
            claim,
            key,
            position,
            declared
        )
        .execute(&mut *connection)
        .await?;
    }
    Ok(())
}

pub async fn changes_of(
    connection: &mut SqliteConnection,
    task: TaskId,
) -> Result<Vec<TaskChange>, sqlx::Error> {
    query!(
        r#"SELECT workers.name AS worker, changes.key,
               changes.declared AS "declared: Json<ChangeValues>"
           FROM changes JOIN claims ON claims.id = changes.claim_id
               JOIN workers ON workers.id = claims.worker_id
           WHERE claims.id = (SELECT max(id) FROM claims WHERE task_id = ?1)
               AND claims.lost_as IS NOT 'released'
           ORDER BY changes.position"#,
        task.0
    )
    .map(|row| TaskChange {
        worker: row.worker,
        key: row.key,
        values: row.declared.0,
    })
    .fetch_all(connection)
    .await
}
