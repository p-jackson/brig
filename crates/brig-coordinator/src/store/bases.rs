use std::path::PathBuf;

use brig_domain::{CommitId, TaskId};
use sqlx::sqlite::SqliteConnection;
use sqlx::{query, query_scalar};

use super::Store;
use super::moves::undecodable;
use super::progress::changes_of_claim;

pub struct UncheckedBase {
    pub claim: i64,
    pub task: TaskId,
    pub was_looked_for: bool,
    pub base: CommitId,
    pub checkout: PathBuf,
    pub known_starts: Vec<CommitId>,
}

pub struct CheckedBase {
    pub claim: i64,
    pub base: CommitId,
    pub was_found: bool,
}

impl Store {
    pub async fn unchecked_base(&self, worker: i64) -> Result<Option<UncheckedBase>, sqlx::Error> {
        let mut connection = self.reading.acquire().await?;
        let held = query!(
            r#"SELECT claims.id AS "id!", task_id, checkout AS "checkout!"
               FROM claims
                   JOIN workers ON workers.id = claims.worker_id
               WHERE worker_id = ?1 AND ended_at_ms IS NULL AND checkout IS NOT NULL"#,
            worker
        )
        .fetch_optional(&mut *connection)
        .await?;
        let Some(held) = held else {
            return Ok(None);
        };
        let changes = changes_of_claim(&mut connection, held.id).await?;
        let lowest = changes.into_iter().next().and_then(|it| it.commits);
        let Some(lowest) = lowest.filter(|it| it.is_base_unchecked) else {
            return Ok(None);
        };
        Ok(Some(UncheckedBase {
            claim: held.id,
            task: TaskId(held.task_id),
            was_looked_for: lowest.was_base_looked_for,
            base: lowest.base,
            checkout: held.checkout.into(),
            known_starts: known_starts(&mut connection, held.id, TaskId(held.task_id)).await?,
        }))
    }
}

pub async fn known_starts(
    connection: &mut SqliteConnection,
    claim: i64,
    task: TaskId,
) -> Result<Vec<CommitId>, sqlx::Error> {
    let starts = query_scalar!(
        r#"SELECT base AS "start!" FROM checked_bases WHERE claim_id = ?1 AND was_found = 1
           UNION
           SELECT later.head FROM task_dependencies
               JOIN tasks ON tasks.id = task_dependencies.task_id
               JOIN tasks AS dependencies ON dependencies.id = dependency_id
                   AND dependencies.repository_id = tasks.repository_id
               JOIN claims ON claims.task_id = dependency_id
               JOIN moves ON moves.claim_id = claims.id
               JOIN pull_requests ON pull_requests.move_id = moves.id
               JOIN pull_requests AS later ON later.url = pull_requests.url
           WHERE task_dependencies.task_id = ?2"#,
        claim,
        task.0
    )
    .fetch_all(connection)
    .await?;
    let starts = starts.into_iter();
    starts.map(|it| it.parse().map_err(undecodable)).collect()
}

pub async fn record_checked_base(
    connection: &mut SqliteConnection,
    claim: i64,
    base: &CommitId,
    was_found: bool,
) -> Result<(), sqlx::Error> {
    let base = base.as_str();
    query!(
        "INSERT INTO checked_bases (claim_id, base, was_found) VALUES (?1, ?2, ?3)
         ON CONFLICT DO UPDATE SET was_found = excluded.was_found WHERE was_found = 0",
        claim,
        base,
        was_found
    )
    .execute(connection)
    .await?;
    Ok(())
}
