use std::cmp::Reverse;

use brig_domain::{TaskId, TaskKind, TaskState};
use brig_proto::worker::RefusalReason;
use jiff::Timestamp;
use sqlx::sqlite::{SqliteConnection, SqliteTransaction};
use sqlx::{query, query_scalar};

use super::Store;
use super::attachments::may_read_attachments;
use super::tasks::{summaries, task};
use crate::claims::{NextTask, WorkerCallError};
use crate::{StoreError, Task, TaskSummary};

pub struct Call {
    pub transaction: SqliteTransaction<'static>,
    worker: i64,
    pub held: Option<Held>,
}

pub struct Held {
    pub claim: i64,
    pub task: TaskId,
    project: i64,
    pub is_start_confirmed: bool,
}

pub fn holding(held: Option<&Held>, task: TaskId) -> Result<&Held, RefusalReason> {
    let held = held.ok_or(RefusalReason::NoTaskHeld)?;
    if held.task == task {
        Ok(held)
    } else {
        Err(RefusalReason::NotAllowed)
    }
}

impl Store {
    pub async fn hello(&self, worker: i64, at: Timestamp) -> Result<(), WorkerCallError> {
        let mut transaction = self.begin_change().await?;
        check_in(&mut transaction, worker, at).await?;
        transaction.commit().await?;
        Ok(())
    }

    pub async fn next_task(
        &self,
        worker: i64,
        at: Timestamp,
    ) -> Result<Option<NextTask>, WorkerCallError> {
        let mut call = self.begin_call(worker, at).await?;
        let (id, is_newly_claimed) = if let Some(held) = &call.held {
            (held.task, !held.is_start_confirmed)
        } else if let Some(id) = first_claimable(&mut call.transaction).await? {
            claim(&mut call.transaction, id, call.worker, at).await?;
            (id, true)
        } else {
            call.transaction.commit().await?;
            return Ok(None);
        };
        let task = task(&mut call.transaction, id)
            .await?
            .ok_or(sqlx::Error::RowNotFound)?;
        call.transaction.commit().await?;
        Ok(Some(NextTask {
            task,
            is_newly_claimed,
        }))
    }

    pub async fn confirm_start(
        &self,
        worker: i64,
        task: TaskId,
        at: Timestamp,
    ) -> Result<(), WorkerCallError> {
        let mut call = self.begin_call(worker, at).await?;
        let held = holding(call.held.as_ref(), task)?;
        let at = at.as_millisecond();
        query!(
            "UPDATE claims SET start_confirmed_at_ms = coalesce(start_confirmed_at_ms, ?1)
             WHERE id = ?2",
            at,
            held.claim
        )
        .execute(&mut *call.transaction)
        .await?;
        call.transaction.commit().await?;
        Ok(())
    }

    pub async fn check_in(
        &self,
        worker: i64,
        at: Timestamp,
    ) -> Result<Option<(TaskId, String)>, WorkerCallError> {
        let mut call = self.begin_call(worker, at).await?;
        let held = match &call.held {
            None => None,
            Some(held) => {
                let title = query_scalar!("SELECT title FROM tasks WHERE id = ?1", held.task.0)
                    .fetch_one(&mut *call.transaction)
                    .await?;
                Some((held.task, title))
            }
        };
        call.transaction.commit().await?;
        Ok(held)
    }

    pub async fn tasks_in_held_project(
        &self,
        worker: i64,
        at: Timestamp,
    ) -> Result<Vec<TaskSummary>, WorkerCallError> {
        let mut call = self.begin_call(worker, at).await?;
        let held = call.held.as_ref().ok_or(RefusalReason::NoTaskHeld)?;
        let tasks = summaries(&mut call.transaction, Some(held.project), None).await?;
        call.transaction.commit().await?;
        Ok(tasks)
    }

    pub async fn task_in_held_project(
        &self,
        worker: i64,
        id: TaskId,
        at: Timestamp,
    ) -> Result<(Task, bool), WorkerCallError> {
        let mut call = self.begin_call(worker, at).await?;
        let held = call.held.as_ref().ok_or(RefusalReason::NoTaskHeld)?;
        let is_in_the_project = query_scalar!(
            r#"SELECT EXISTS (SELECT 1 FROM tasks WHERE id = ?1 AND project_id = ?2)
                   AS "exists!: bool""#,
            id.0,
            held.project
        )
        .fetch_one(&mut *call.transaction)
        .await?;
        if !is_in_the_project {
            return Err(RefusalReason::NotAllowed.into());
        }
        let is_held = held.task == id;
        let mut task = task(&mut call.transaction, id)
            .await?
            .ok_or(RefusalReason::NotAllowed)?;
        if !may_read_attachments(&mut call.transaction, held.task, id).await? {
            task.attachments.clear();
        }
        call.transaction.commit().await?;
        Ok((task, is_held))
    }

    pub async fn begin_call(&self, worker: i64, at: Timestamp) -> Result<Call, WorkerCallError> {
        let mut transaction = self.begin_change().await?;
        if !check_in(&mut transaction, worker, at).await? {
            return Err(RefusalReason::WorkerPending.into());
        }
        let held = query!(
            r#"SELECT claims.id AS "id!", claims.task_id, tasks.project_id,
                   claims.start_confirmed_at_ms IS NOT NULL AS "is_start_confirmed!: bool"
               FROM claims JOIN tasks ON tasks.id = claims.task_id
               WHERE claims.worker_id = ?1 AND claims.ended_at_ms IS NULL"#,
            worker
        )
        .fetch_optional(&mut *transaction)
        .await
        .map_err(StoreError::Read)?;
        Ok(Call {
            transaction,
            worker,
            held: held.map(|row| Held {
                claim: row.id,
                task: TaskId(row.task_id),
                project: row.project_id,
                is_start_confirmed: row.is_start_confirmed,
            }),
        })
    }
}

async fn check_in(
    connection: &mut SqliteConnection,
    worker: i64,
    at: Timestamp,
) -> Result<bool, sqlx::Error> {
    let at = at.as_millisecond();
    query_scalar!(
        r#"UPDATE workers SET last_check_in_at_ms = ?1 WHERE id = ?2
           RETURNING confirmed_at_ms IS NOT NULL AS "is_confirmed!: bool""#,
        at,
        worker
    )
    .fetch_one(connection)
    .await
}

async fn first_claimable(connection: &mut SqliteConnection) -> Result<Option<TaskId>, sqlx::Error> {
    let tasks = summaries(connection, None, None).await?;
    Ok(tasks
        .into_iter()
        .filter(|task| task.state == TaskState::Ready && task.kind == TaskKind::Report)
        .min_by_key(|task| (Reverse(task.priority), task.id))
        .map(|task| task.id))
}

async fn claim(
    connection: &mut SqliteConnection,
    task: TaskId,
    worker: i64,
    at: Timestamp,
) -> Result<(), sqlx::Error> {
    let at = at.as_millisecond();
    query!(
        "INSERT INTO claims (task_id, worker_id, brig_worker_version, kit_hash, claimed_at_ms)
         SELECT ?1, id, brig_worker_version, kit_hash, ?2 FROM workers WHERE id = ?3",
        task.0,
        at,
        worker
    )
    .execute(connection)
    .await?;
    Ok(())
}
