use std::collections::BTreeSet;

use brig_domain::{NewWorker, RepositoryName, TaskId, TokenHash, WorkerName, WorkerRemoval};
use jiff::Timestamp;
use sqlx::sqlite::SqliteConnection;
use sqlx::types::Json;
use sqlx::{query, query_scalar};

use super::Store;
use super::changes::record_change;
use super::claims::end_claim;
use super::refusals::refusals;
use super::repositories::repository_id;
use crate::claims::ClaimEnd;
use crate::silence::Silence;
use crate::{
    Change, ChangeError, Door, HoldPaneError, RefusalRow, RemovedWorker, StoreError, Unknown,
};

pub struct StoredWorker {
    pub id: i64,
    pub name: String,
    pub repository_name: Option<String>,
    pub token_hash: TokenHash,
    pub port: u16,
    pub brig_worker_version: String,
    pub kit_hash: String,
    pub kits: Option<Vec<String>>,
    pub is_confirmed: bool,
    pub is_removed: bool,
    pub last_check_in_at: Option<Timestamp>,
    pub held_task: Option<HeldTask>,
    pub idle_since: Option<Timestamp>,
}

pub struct HeldTask {
    pub id: TaskId,
    pub title: String,
    pub project: String,
    pub waits_for_review: bool,
    pub is_stuck: bool,
    pub waits_since: Option<Timestamp>,
}

impl StoredWorker {
    pub fn is_silent(&self, silence: &Silence<'_>) -> bool {
        let task = self.held_task.as_ref();
        task.is_some_and(|task| !task.waits_for_review) && silence.is_silent(self.id)
    }
}

struct Standing {
    id: i64,
    is_confirmed: bool,
    is_removed: bool,
    held_task: Option<TaskId>,
    checkout: Option<String>,
}

impl Store {
    pub async fn add_pending_worker(
        &self,
        worker: &NewWorker,
        token_hash: &TokenHash,
        port: u16,
        at: Timestamp,
        door: Door,
    ) -> Result<(i64, WorkerName), ChangeError> {
        let mut transaction = self.begin_change().await?;
        let repository = match &worker.repository {
            None => None,
            Some(name) => Some(
                repository_id(&mut transaction, name)
                    .await?
                    .ok_or_else(|| Unknown::Repository(name.clone()))?,
            ),
        };
        let name = free_name(&mut transaction, worker).await?;
        let text = name.as_str();
        let token_hash = &token_hash.as_bytes()[..];
        let kits = Json(&worker.kits);
        let inserted = query!(
            "INSERT INTO workers
                 (name, repository_id, checkout, token_hash, port, brig_worker_version, kit_hash,
                  kits)
             VALUES (?1, ?2, (SELECT path FROM repositories WHERE id = ?2), ?3, ?4, ?5, ?6, ?7)",
            text,
            repository,
            token_hash,
            port,
            worker.brig_worker_version,
            worker.kit_hash,
            kits
        )
        .execute(&mut *transaction)
        .await?;
        let change = Change::WorkerRegistered {
            name: name.to_string(),
        };
        record_change(&mut transaction, at, door, change).await?;
        transaction.commit().await?;
        Ok((inserted.last_insert_rowid(), name))
    }

    pub async fn confirm_worker(
        &self,
        name: &WorkerName,
        at: Timestamp,
        door: Door,
    ) -> Result<(), ChangeError> {
        let mut transaction = self.begin_change().await?;
        let worker = standing(&mut transaction, name).await?;
        let worker = worker.ok_or_else(|| Unknown::Worker(name.clone()))?;
        if worker.is_removed {
            return Err(Unknown::Worker(name.clone()).into());
        }
        if worker.is_confirmed {
            return Ok(());
        }
        let at_ms = at.as_millisecond();
        query!(
            "UPDATE workers SET confirmed_at_ms = ?1 WHERE id = ?2",
            at_ms,
            worker.id
        )
        .execute(&mut *transaction)
        .await?;
        let change = Change::WorkerConfirmed {
            name: name.to_string(),
        };
        record_change(&mut transaction, at, door, change).await?;
        transaction.commit().await?;
        Ok(())
    }

    pub async fn remove_worker(
        &self,
        removal: &WorkerRemoval,
        at: Timestamp,
        door: Door,
    ) -> Result<(RemovedWorker, Option<TaskId>), ChangeError> {
        let name = &removal.name;
        let mut transaction = self.begin_change().await?;
        let worker = standing(&mut transaction, name).await?;
        let worker = worker.ok_or_else(|| Unknown::Worker(name.clone()))?;
        if removal.id.is_some_and(|id| id != worker.id) {
            return Err(Unknown::Worker(name.clone()).into());
        }
        let removed = RemovedWorker {
            id: worker.id,
            checkout: worker.checkout,
        };
        if worker.is_removed {
            return Ok((removed, None));
        }
        if let Some(task) = worker.held_task {
            if !removal.is_forced {
                let worker = name.clone();
                return Err(ChangeError::WorkerHoldsTask { worker, task });
            }
            end_claim(&mut transaction, task, Some(ClaimEnd::Released), at).await?;
        }
        let at_ms = at.as_millisecond();
        query!(
            "UPDATE workers SET removed_at_ms = ?1 WHERE id = ?2",
            at_ms,
            worker.id
        )
        .execute(&mut *transaction)
        .await?;
        let change = Change::WorkerRemoved {
            name: name.to_string(),
            task_id: worker.held_task.map(|task| task.0),
        };
        record_change(&mut transaction, at, door, change).await?;
        transaction.commit().await?;
        Ok((removed, worker.held_task))
    }

    pub async fn free_worker_name(&self, id: i64, at: Timestamp) -> Result<(), ChangeError> {
        let at_ms = at.as_millisecond();
        let mut change = self.begin_change().await?;
        let freed = query!(
            "UPDATE workers SET name_freed_at_ms = coalesce(name_freed_at_ms, ?1)
             WHERE id = ?2 AND removed_at_ms IS NOT NULL",
            at_ms,
            id
        )
        .execute(&mut *change)
        .await?;
        change.commit().await?;
        if freed.rows_affected() == 0 {
            return Err(Unknown::RemovedWorker(id).into());
        }
        Ok(())
    }

    pub async fn worker_to_open(&self, name: &WorkerName) -> Result<i64, HoldPaneError> {
        let mut connection = self.reading.acquire().await?;
        let worker = standing(&mut connection, name).await?;
        let worker = worker.ok_or_else(|| Unknown::Worker(name.clone()))?;
        if worker.is_confirmed || worker.is_removed {
            Ok(worker.id)
        } else {
            Err(HoldPaneError::Unfinished(name.clone()))
        }
    }

    pub async fn last_port_of(&self, name: &WorkerName) -> Result<Option<u16>, StoreError> {
        let name = name.as_str();
        query_scalar!(
            r#"SELECT port AS "port: u16" FROM workers WHERE name = ?1 ORDER BY id DESC LIMIT 1"#,
            name
        )
        .fetch_optional(&self.reading)
        .await
        .map_err(StoreError::Read)
    }

    pub async fn workers(&self) -> Result<Vec<StoredWorker>, StoreError> {
        let workers = async { workers(&mut *self.reading.acquire().await?).await };
        workers.await.map_err(StoreError::Read)
    }

    pub async fn workers_and_refusals(
        &self,
    ) -> Result<(Vec<StoredWorker>, Vec<RefusalRow>), StoreError> {
        let both = async {
            let mut transaction = self.reading.begin().await?;
            let workers = workers(&mut transaction).await?;
            Ok((workers, refusals(&mut transaction).await?))
        };
        both.await.map_err(StoreError::Read)
    }
}

async fn workers(connection: &mut SqliteConnection) -> Result<Vec<StoredWorker>, sqlx::Error> {
    query!(
        r#"SELECT workers.id AS "id!", workers.name, repositories.name AS "repository_name?",
               token_hash AS "token_hash: [u8; 32]", port AS "port: u16",
               workers.brig_worker_version,
               workers.kit_hash,
               workers.kits AS "kits: Json<Vec<String>>", confirmed_at_ms, last_check_in_at_ms,
               workers.removed_at_ms IS NOT NULL AS "is_removed!: bool",
               tasks.id AS "task_id?", tasks.title AS "title?", projects.name AS "project?",
               (SELECT moves.accepted_at_ms
                FROM claims_waiting_for_review AS waiting JOIN moves ON moves.id = verdict_id
                WHERE waiting.claim_id = claims.id) AS "waits_for_review_since_ms?: i64",
               (SELECT min(said_at_ms) FROM stuck_reasons
                WHERE claim_id = claims.id AND stuck_reasons.ended_at_ms IS NULL)
                   AS "stuck_since_ms?: i64",
               coalesce((SELECT max(ended_at_ms) FROM claims WHERE worker_id = workers.id),
                   confirmed_at_ms) AS "free_since_ms: i64"
           FROM workers LEFT JOIN repositories ON repositories.id = workers.repository_id
               LEFT JOIN claims ON claims.worker_id = workers.id AND claims.ended_at_ms IS NULL
               LEFT JOIN tasks ON tasks.id = claims.task_id
               LEFT JOIN projects ON projects.id = tasks.project_id
           WHERE name_freed_at_ms IS NULL
           ORDER BY workers.name"#
    )
    .try_map(|row| {
        let waits = [row.waits_for_review_since_ms, row.stuck_since_ms];
        let waits_since = time(waits.into_iter().flatten().min())?;
        let held = row.task_id.zip(row.title.zip(row.project));
        let held_task = held.map(|(id, (title, project))| HeldTask {
            id: TaskId(id),
            title,
            project,
            waits_for_review: row.waits_for_review_since_ms.is_some(),
            is_stuck: row.stuck_since_ms.is_some(),
            waits_since,
        });
        let free_since_ms = row
            .free_since_ms
            .filter(|_| held_task.is_none() && !row.is_removed);
        Ok(StoredWorker {
            id: row.id,
            name: row.name,
            repository_name: row.repository_name,
            token_hash: TokenHash::from_bytes(row.token_hash),
            port: row.port,
            brig_worker_version: row.brig_worker_version,
            kit_hash: row.kit_hash,
            kits: row.kits.map(|kits| kits.0),
            is_confirmed: row.confirmed_at_ms.is_some(),
            is_removed: row.is_removed,
            last_check_in_at: time(row.last_check_in_at_ms)?,
            held_task,
            idle_since: time(free_since_ms)?,
        })
    })
    .fetch_all(connection)
    .await
}

fn time(at_ms: Option<i64>) -> Result<Option<Timestamp>, sqlx::Error> {
    at_ms
        .map(Timestamp::from_millisecond)
        .transpose()
        .map_err(|error| sqlx::Error::Decode(error.into()))
}

async fn free_name(
    connection: &mut SqliteConnection,
    worker: &NewWorker,
) -> Result<WorkerName, ChangeError> {
    let taken: BTreeSet<String> =
        query_scalar!("SELECT name FROM workers WHERE name_freed_at_ms IS NULL")
            .fetch_all(connection)
            .await?
            .into_iter()
            .collect();
    if let Some(name) = &worker.name {
        return if taken.contains(name.as_str()) {
            Err(ChangeError::WorkerNameTaken(name.clone()))
        } else {
            Ok(name.clone())
        };
    }
    let mut number = 1;
    loop {
        let repository = worker.repository.as_ref();
        let Some(name) = WorkerName::by_number(repository, number) else {
            let name = repository.map_or_else(String::new, RepositoryName::to_string);
            return Err(ChangeError::NoWorkerNameLeft(name));
        };
        if !taken.contains(name.as_str()) {
            return Ok(name);
        }
        number += 1;
    }
}

impl Store {
    pub async fn is_confirmed(&self, worker: i64) -> Result<bool, StoreError> {
        query_scalar!(
            r#"SELECT confirmed_at_ms IS NOT NULL AS "is_confirmed!: bool" FROM workers
               WHERE id = ?1"#,
            worker
        )
        .fetch_one(&self.reading)
        .await
        .map_err(StoreError::Read)
    }
}

async fn standing(
    connection: &mut SqliteConnection,
    name: &WorkerName,
) -> Result<Option<Standing>, sqlx::Error> {
    let text = name.as_str();
    query!(
        r#"SELECT workers.id AS "id!", confirmed_at_ms IS NOT NULL AS "is_confirmed!: bool",
               workers.removed_at_ms IS NOT NULL AS "is_removed!: bool",
               claims.task_id AS "task_id?", checkout
           FROM workers
               LEFT JOIN claims ON claims.worker_id = workers.id AND claims.ended_at_ms IS NULL
           WHERE workers.name = ?1 AND name_freed_at_ms IS NULL"#,
        text
    )
    .fetch_optional(connection)
    .await
    .map(|found| {
        found.map(|row| Standing {
            id: row.id,
            is_confirmed: row.is_confirmed,
            is_removed: row.is_removed,
            held_task: row.task_id.map(TaskId),
            checkout: row.checkout,
        })
    })
}
