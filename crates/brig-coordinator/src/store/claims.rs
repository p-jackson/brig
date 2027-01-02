use std::cmp::Reverse;

use brig_domain::{RiskLevel, ShownClaim, TaskId, TaskKind, TaskState, WorkStanding};
use brig_proto::worker::RefusalReason;
use jiff::Timestamp;
use sqlx::sqlite::{SqliteConnection, SqliteTransaction};
use sqlx::{query, query_as, query_scalar};

use super::Store;
use super::attachments::may_read_workers_text;
use super::tasks::{is_in_project, summaries, task};
use crate::claims::{ClaimEnd, LostTask, NextTask, Standing, WorkerCallError};
use crate::silence::{Holder, Silence};
use crate::{PastClaim, StoreError, Task, TaskSummary};

pub struct Call {
    pub transaction: SqliteTransaction<'static>,
    worker: i64,
    pub held: Option<Held>,
    lost: Option<LostTask>,
    has_asked_again: bool,
}

pub struct Held {
    pub claim: i64,
    pub task: TaskId,
    pub kind: TaskKind,
    pub project: i64,
    pub minimum_risk: Option<RiskLevel>,
    title: String,
    pub is_start_confirmed: bool,
    pub is_stuck: bool,
    pub waits_for_review: bool,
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

    pub async fn find_next_task(
        &self,
        worker: i64,
        silence: &Silence<'_>,
    ) -> Result<(Option<NextTask>, SqliteTransaction<'static>), WorkerCallError> {
        let at = silence.now;
        let mut call = self.begin_call(worker, at).await?;
        let (id, is_newly_claimed) = if let Some(held) = &call.held {
            (held.task, !held.is_start_confirmed)
        } else if let Some(id) =
            first_claimable(&mut call.transaction, call.worker, silence).await?
        {
            claim(&mut call.transaction, id, call.worker, at).await?;
            (id, true)
        } else {
            ask_again(&mut call.transaction, call.worker, at).await?;
            return Ok((None, call.transaction));
        };
        let task = task(&mut call.transaction, silence, id)
            .await?
            .ok_or(sqlx::Error::RowNotFound)?;
        let next = NextTask {
            task,
            is_newly_claimed,
        };
        Ok((Some(next), call.transaction))
    }

    pub async fn confirm_start(
        &self,
        worker: i64,
        task: TaskId,
        at: Timestamp,
    ) -> Result<(), WorkerCallError> {
        let mut call = self.begin_call_about(task, worker, at).await?;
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

    pub async fn check_in(&self, worker: i64, at: Timestamp) -> Result<Standing, WorkerCallError> {
        let call = self.begin_call(worker, at).await?;
        call.transaction.commit().await?;
        Ok(match (call.held, call.lost) {
            (Some(Held { task, title, .. }), _) => Standing::Holds { id: task, title },
            (None, Some(lost)) if !call.has_asked_again => Standing::Lost(lost),
            (None, _) => Standing::HoldsNothing,
        })
    }

    pub async fn tasks_in_held_project(
        &self,
        worker: i64,
        silence: &Silence<'_>,
    ) -> Result<Vec<TaskSummary>, WorkerCallError> {
        let mut call = self.begin_call(worker, silence.now).await?;
        let held = call.held.as_ref().ok_or(RefusalReason::NoTaskHeld)?;
        let tasks = summaries(&mut call.transaction, silence, Some(held.project), None).await?;
        call.transaction.commit().await?;
        Ok(tasks)
    }

    pub async fn task_in_held_project(
        &self,
        worker: i64,
        id: TaskId,
        silence: &Silence<'_>,
    ) -> Result<(Task, bool), WorkerCallError> {
        let mut call = self.begin_call_about(id, worker, silence.now).await?;
        let held = call.held.as_ref().ok_or(RefusalReason::NoTaskHeld)?;
        if !is_in_project(&mut call.transaction, id, held.project).await? {
            return Err(RefusalReason::NotAllowed.into());
        }
        let is_held = held.task == id;
        let mut task = task(&mut call.transaction, silence, id)
            .await?
            .ok_or(RefusalReason::NotAllowed)?;
        if !may_read_workers_text(&mut call.transaction, held.task, id).await? {
            let attachments = &mut task.attachments;
            attachments.retain(|attachment| attachment.worker.is_none());
            task.report = None;
        }
        call.transaction.commit().await?;
        Ok((task, is_held))
    }

    pub async fn work_standing(
        &self,
        worker: i64,
        silence: &Silence<'_>,
    ) -> Result<(WorkStanding, Option<TaskId>), StoreError> {
        let mut transaction = self.reading.begin().await?;
        let found = query!(
            r#"SELECT removed_at_ms IS NOT NULL AS "is_removed!: bool",
                   (SELECT task_id FROM claims WHERE worker_id = workers.id AND ended_at_ms IS NULL)
                       AS "held_task: i64"
               FROM workers WHERE id = ?1"#,
            worker
        )
        .fetch_one(&mut *transaction)
        .await?;
        if found.is_removed {
            return Ok((WorkStanding::Removed, None));
        }
        if let Some(task) = found.held_task {
            return Ok((WorkStanding::HoldingTask, Some(TaskId(task))));
        }
        let claimable = first_claimable(&mut transaction, worker, silence).await?;
        let standing = claimable.map_or(WorkStanding::NothingToDo, |_| WorkStanding::TaskClaimable);
        Ok((standing, None))
    }

    pub async fn holders_to_hear_from(&self) -> Result<Vec<Holder>, StoreError> {
        query!(
            r#"SELECT claims.id AS "id!", claims.task_id, claims.worker_id, workers.name,
                   workers.quiet_periods
               FROM claims JOIN workers ON workers.id = claims.worker_id
               WHERE claims.ended_at_ms IS NULL
                   AND claims.id NOT IN (SELECT claim_id FROM claims_waiting_for_review)
               ORDER BY claims.id"#
        )
        .map(|row| Holder {
            claim: row.id,
            worker: row.worker_id,
            worker_name: row.name,
            task: TaskId(row.task_id),
            quiet_period: row.quiet_periods,
        })
        .fetch_all(&self.reading)
        .await
        .map_err(StoreError::Read)
    }

    pub async fn quiet_period(&self, worker: i64) -> Result<i64, StoreError> {
        query_scalar!("SELECT quiet_periods FROM workers WHERE id = ?1", worker)
            .fetch_one(&self.reading)
            .await
            .map_err(StoreError::Read)
    }

    pub async fn quiet_periods(&self) -> Result<Vec<(i64, i64)>, StoreError> {
        query!("SELECT id, quiet_periods FROM workers")
            .map(|row| (row.id, row.quiet_periods))
            .fetch_all(&self.reading)
            .await
            .map_err(StoreError::Read)
    }

    pub async fn claim(
        &self,
        task: TaskId,
        shown: ShownClaim,
    ) -> Result<Option<PastClaim>, StoreError> {
        query_as!(
            PastClaim,
            r#"SELECT workers.name AS worker, claims.lost_as AS "lost_as: ClaimEnd",
                   coalesce(workers.last_check_in_at_ms <> ?3, 0) AS "has_checked_in!: bool"
               FROM claims JOIN workers ON workers.id = claims.worker_id
               WHERE claims.id = ?1 AND claims.task_id = ?2"#,
            shown.id.0,
            task.0,
            shown.held_up.silent_since_ms
        )
        .fetch_optional(&self.reading)
        .await
        .map_err(StoreError::Read)
    }

    pub async fn begin_call(&self, worker: i64, at: Timestamp) -> Result<Call, WorkerCallError> {
        let mut transaction = self.begin_change().await?;
        if !check_in(&mut transaction, worker, at).await? {
            return Err(RefusalReason::WorkerPending.into());
        }
        let latest = query!(
            r#"SELECT claims.id AS "id!", claims.task_id, tasks.kind, tasks.project_id,
                   tasks.title, tasks.minimum_risk,
                   claims.start_confirmed_at_ms IS NOT NULL AS "is_start_confirmed!: bool",
                   claims.ended_at_ms IS NULL AS "is_open!: bool",
                   claims.lost_as AS "lost_as: ClaimEnd",
                   EXISTS (SELECT 1 FROM stuck_reasons
                           WHERE claim_id = claims.id AND stuck_reasons.ended_at_ms IS NULL)
                       AS "is_stuck!: bool",
                   EXISTS (SELECT 1 FROM claims_waiting_for_review WHERE claim_id = claims.id)
                       AS "waits_for_review!: bool",
                   claims.asked_again_at_ms IS NOT NULL AS "has_asked_again!: bool"
               FROM claims JOIN tasks ON tasks.id = claims.task_id
               WHERE claims.worker_id = ?1 ORDER BY claims.id DESC LIMIT 1"#,
            worker
        )
        .fetch_optional(&mut *transaction)
        .await
        .map_err(StoreError::Read)?;
        let (mut held, mut lost, mut has_asked_again) = (None, None, false);
        if let Some(row) = latest {
            has_asked_again = row.has_asked_again;
            let (task, title) = (TaskId(row.task_id), row.title);
            let undecodable = |error| sqlx::Error::Decode(Box::new(error));
            if row.is_open {
                held = Some(Held {
                    claim: row.id,
                    task,
                    kind: row.kind.parse().map_err(undecodable)?,
                    project: row.project_id,
                    minimum_risk: row
                        .minimum_risk
                        .map(|level| level.parse().map_err(undecodable))
                        .transpose()?,
                    title,
                    is_start_confirmed: row.is_start_confirmed,
                    is_stuck: row.is_stuck,
                    waits_for_review: row.waits_for_review,
                });
            } else if let Some(end) = row.lost_as {
                let id = task;
                lost = Some(LostTask { id, title, end });
            }
        }
        Ok(Call {
            transaction,
            worker,
            held,
            lost,
            has_asked_again,
        })
    }

    pub async fn begin_call_about(
        &self,
        task: TaskId,
        worker: i64,
        at: Timestamp,
    ) -> Result<Call, WorkerCallError> {
        let mut call = self.begin_call(worker, at).await?;
        match call.lost.take_if(|lost| lost.id == task) {
            None => Ok(call),
            Some(lost) => {
                call.transaction.commit().await?;
                Err(WorkerCallError::NoLongerHeld(lost))
            }
        }
    }
}

async fn check_in(
    connection: &mut SqliteConnection,
    worker: i64,
    at: Timestamp,
) -> Result<bool, WorkerCallError> {
    let at = at.as_millisecond();
    query_scalar!(
        r#"UPDATE workers SET last_check_in_at_ms = ?1, quiet_periods = quiet_periods + 1
           WHERE id = ?2 AND removed_at_ms IS NULL
           RETURNING confirmed_at_ms IS NOT NULL AS "is_confirmed!: bool""#,
        at,
        worker
    )
    .fetch_optional(connection)
    .await?
    .ok_or_else(|| RefusalReason::NotAllowed.into())
}

async fn ask_again(
    connection: &mut SqliteConnection,
    worker: i64,
    at: Timestamp,
) -> Result<(), sqlx::Error> {
    let at = at.as_millisecond();
    query!(
        "UPDATE claims SET asked_again_at_ms = coalesce(asked_again_at_ms, ?1)
         WHERE id = (SELECT max(id) FROM claims WHERE worker_id = ?2) AND lost_as IS NOT NULL",
        at,
        worker
    )
    .execute(connection)
    .await?;
    Ok(())
}

async fn first_claimable(
    connection: &mut SqliteConnection,
    worker: i64,
    silence: &Silence<'_>,
) -> Result<Option<TaskId>, sqlx::Error> {
    let its_repository = query_scalar!(
        r#"SELECT repositories.name AS "name?"
           FROM workers LEFT JOIN repositories ON repositories.id = workers.repository_id
           WHERE workers.id = ?1"#,
        worker
    )
    .fetch_one(&mut *connection)
    .await?;
    let tasks = summaries(connection, silence, None, None).await?;
    Ok(tasks
        .into_iter()
        .filter(|task| task.state == TaskState::Ready)
        .filter(|task| task.repository.is_none() || task.repository == its_repository)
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

pub async fn end_claim(
    connection: &mut SqliteConnection,
    task: TaskId,
    lost_as: Option<ClaimEnd>,
    at: Timestamp,
) -> Result<(), sqlx::Error> {
    let at = at.as_millisecond();
    query!(
        "UPDATE claims SET ended_at_ms = ?1, lost_as = ?2 WHERE task_id = ?3 AND ended_at_ms IS NULL",
        at,
        lost_as,
        task.0
    )
    .execute(connection)
    .await?;
    Ok(())
}
