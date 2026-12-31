use std::collections::HashMap;
use std::path::PathBuf;

use brig_domain::{NewMove, TaskId};
use brig_proto::worker::{Move, Refusal, RefusalReason};
use jiff::Timestamp;
use sqlx::sqlite::SqliteConnection;
use sqlx::{query, query_scalar};

use super::Store;
use super::changes::record_change;
use super::claims::{Held, holding};
use super::moves::{check, last_move};
use crate::claims::WorkerCallError;
use crate::git::{GitError, MOST_FETCHED_FOR_A_CLAIM};
use crate::tidy_up::TidyUpError;
use crate::{Change, Door};

pub enum BegunReport {
    Accepted,
    ToFetch {
        source: Source,
        accepted_next: Vec<Move>,
    },
}

pub struct Source {
    pub claim: i64,
    pub worker_name: String,
    pub checkout: PathBuf,
    pub room: u64,
}

impl Store {
    pub async fn begin_report(
        &self,
        worker: i64,
        made: &NewMove,
        at: Timestamp,
    ) -> Result<BegunReport, WorkerCallError> {
        let mut call = self.begin_call_about(made.task, worker, at).await?;
        let last = last_move(&mut call.transaction, worker, made.task).await?;
        if last.as_ref().is_some_and(|last| last.is_repeated_by(made)) {
            call.transaction.commit().await?;
            return Ok(BegunReport::Accepted);
        }
        let held = holding(call.held.as_ref(), made.task)?;
        let allowed = check(&mut call.transaction, held, last.as_ref(), made).await?;
        let source = source_of(&mut call.transaction, held, worker).await?;
        let source = source.ok_or_else(|| {
            let refusal = Refusal::from(RefusalReason::CommitNotTaken).naming("commit");
            let refusal = refusal.accepting(allowed.accepted_next.iter().copied());
            WorkerCallError::from(refusal).about(made.task)
        })?;
        Ok(BegunReport::ToFetch {
            source,
            accepted_next: allowed.accepted_next,
        })
    }

    pub async fn delete_kept_commit(
        &self,
        leftover: i64,
        change: Change,
        at: Timestamp,
        door: Door,
        forget: impl Future<Output = Result<(), GitError>>,
    ) -> Result<(), TidyUpError> {
        let mut transaction = self.begin_change().await?;
        record_change(&mut transaction, at, door, change).await?;
        let at = at.as_millisecond();
        query!(
            "UPDATE kept_commits SET deleted_at_ms = ?1 WHERE leftover_id = ?2",
            at,
            leftover
        )
        .execute(&mut *transaction)
        .await?;
        forget.await?;
        transaction.commit().await?;
        Ok(())
    }
}

pub async fn source_of(
    connection: &mut SqliteConnection,
    held: &Held,
    worker: i64,
) -> Result<Option<Source>, sqlx::Error> {
    let of_worker = query!("SELECT name, checkout FROM workers WHERE id = ?1", worker)
        .fetch_one(&mut *connection)
        .await?;
    let fetched = query_scalar!("SELECT fetched_bytes FROM claims WHERE id = ?1", held.claim)
        .fetch_one(connection)
        .await?;
    let fetched = u64::try_from(fetched).unwrap_or_default();
    Ok(of_worker.checkout.map(|checkout| Source {
        claim: held.claim,
        worker_name: of_worker.name,
        checkout: checkout.into(),
        room: MOST_FETCHED_FOR_A_CLAIM.saturating_sub(fetched),
    }))
}

pub async fn keep_commit(
    connection: &mut SqliteConnection,
    report: i64,
    at: Timestamp,
) -> Result<(), sqlx::Error> {
    let at = at.as_millisecond();
    let kept = query!("INSERT INTO leftovers (kept_at_ms) VALUES (?1)", at)
        .execute(&mut *connection)
        .await?;
    let leftover = kept.last_insert_rowid();
    query!(
        "INSERT INTO kept_commits (move_id, leftover_id) VALUES (?1, ?2)",
        report,
        leftover
    )
    .execute(connection)
    .await?;
    Ok(())
}

pub struct StoredReport {
    pub attachment: i64,
    pub commit: Option<String>,
    pub branch: Option<String>,
}

pub async fn reports_of_task_and_its_dependencies(
    connection: &mut SqliteConnection,
    task: TaskId,
) -> Result<HashMap<i64, StoredReport>, sqlx::Error> {
    let reports = query!(
        "SELECT claims.task_id, move_attachments.attachment_id, moves.head, moves.branch
         FROM moves JOIN claims ON claims.id = moves.claim_id
             JOIN move_attachments ON move_attachments.move_id = moves.id
         WHERE moves.kind = 'report'
             AND (claims.task_id = ?1 OR claims.task_id IN
                 (SELECT dependency_id FROM task_dependencies WHERE task_id = ?1))",
        task.0
    )
    .map(|row| {
        let report = StoredReport {
            attachment: row.attachment_id,
            commit: row.head,
            branch: row.branch,
        };
        (row.task_id, report)
    })
    .fetch_all(connection)
    .await?;
    Ok(reports.into_iter().collect())
}
