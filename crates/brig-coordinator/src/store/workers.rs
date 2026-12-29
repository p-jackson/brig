use std::collections::BTreeSet;

use brig_domain::{NewWorker, TokenHash, WorkerName};
use jiff::Timestamp;
use sqlx::sqlite::SqliteConnection;
use sqlx::{query, query_scalar};

use super::Store;
use super::changes::record_change;
use super::repositories::repository_id;
use crate::{Change, ChangeError, Door, StoreError, Unknown};

pub struct StoredWorker {
    pub id: i64,
    pub name: String,
    pub repository_name: Option<String>,
    pub token_hash: TokenHash,
    pub port: u16,
    pub brig_worker_version: String,
    pub kit_hash: String,
    pub is_confirmed: bool,
    pub last_check_in_at: Option<Timestamp>,
}

struct Standing {
    id: i64,
    is_confirmed: bool,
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
        let name = free_name(&mut transaction, worker.name.as_ref()).await?;
        let text = name.as_str();
        let repository = match &worker.repository {
            None => None,
            Some(name) => Some(
                repository_id(&mut transaction, name)
                    .await?
                    .ok_or_else(|| Unknown::Repository(name.clone()))?,
            ),
        };
        let token_hash = &token_hash.as_bytes()[..];
        let inserted = query!(
            "INSERT INTO workers
                 (name, repository_id, token_hash, port, brig_worker_version, kit_hash)
             VALUES (?, ?, ?, ?, ?, ?)",
            text,
            repository,
            token_hash,
            port,
            worker.brig_worker_version,
            worker.kit_hash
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

    pub async fn remove_pending_worker(
        &self,
        name: &WorkerName,
        at: Timestamp,
        door: Door,
    ) -> Result<i64, ChangeError> {
        let mut transaction = self.begin_change().await?;
        let worker = standing(&mut transaction, name).await?;
        if worker.is_confirmed {
            return Err(ChangeError::WorkerIsLive(name.clone()));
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
        };
        record_change(&mut transaction, at, door, change).await?;
        transaction.commit().await?;
        Ok(worker.id)
    }

    pub async fn workers(&self) -> Result<Vec<StoredWorker>, StoreError> {
        query!(
            r#"SELECT workers.id AS "id!", workers.name, repositories.name AS "repository_name?",
                   token_hash AS "token_hash: [u8; 32]", port AS "port: u16", brig_worker_version,
                   kit_hash, confirmed_at_ms, last_check_in_at_ms
               FROM workers LEFT JOIN repositories ON repositories.id = workers.repository_id
               WHERE removed_at_ms IS NULL
               ORDER BY workers.name"#
        )
        .try_map(|row| {
            Ok(StoredWorker {
                id: row.id,
                name: row.name,
                repository_name: row.repository_name,
                token_hash: TokenHash::from_bytes(row.token_hash),
                port: row.port,
                brig_worker_version: row.brig_worker_version,
                kit_hash: row.kit_hash,
                is_confirmed: row.confirmed_at_ms.is_some(),
                last_check_in_at: row
                    .last_check_in_at_ms
                    .map(Timestamp::from_millisecond)
                    .transpose()
                    .map_err(|error| sqlx::Error::Decode(error.into()))?,
            })
        })
        .fetch_all(&self.pool)
        .await
        .map_err(StoreError::Read)
    }
}

async fn free_name(
    connection: &mut SqliteConnection,
    wanted: Option<&WorkerName>,
) -> Result<WorkerName, ChangeError> {
    let taken: BTreeSet<String> =
        query_scalar!("SELECT name FROM workers WHERE removed_at_ms IS NULL")
            .fetch_all(connection)
            .await?
            .into_iter()
            .collect();
    if let Some(name) = wanted {
        return if taken.contains(name.as_str()) {
            Err(ChangeError::WorkerNameTaken(name.clone()))
        } else {
            Ok(name.clone())
        };
    }
    let mut number = 1;
    loop {
        let name = WorkerName::for_research(number);
        if !taken.contains(name.as_str()) {
            return Ok(name);
        }
        number += 1;
    }
}

async fn standing(
    connection: &mut SqliteConnection,
    name: &WorkerName,
) -> Result<Standing, ChangeError> {
    let text = name.as_str();
    query!(
        r#"SELECT id AS "id!", confirmed_at_ms IS NOT NULL AS "is_confirmed!: bool"
           FROM workers WHERE name = ?1 AND removed_at_ms IS NULL"#,
        text
    )
    .fetch_optional(connection)
    .await?
    .map(|row| Standing {
        id: row.id,
        is_confirmed: row.is_confirmed,
    })
    .ok_or_else(|| Unknown::Worker(name.clone()).into())
}
