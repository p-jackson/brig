use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use brig_domain::{
    AcceptedMove, ChangeKey, ClaimId, ClaimInTime, ClaimsOfWorker, CoordinatorRun, Downtime, Move,
    ProjectName, Recommendation, SpentOn, TaskId, UsageFilter, UsageOfClaim, UsagePlace, UsageRow,
};
use jiff::Timestamp;
use sqlx::sqlite::SqliteConnection;
use sqlx::types::Json;
use sqlx::{query, query_as, query_scalar};
use tokio_stream::StreamExt;

use super::Store;
use super::changes::time_of;
use super::moves::undecodable;
use super::projects::project_id;
use super::tasks::{has_task, is_in_project};
use crate::usage::{TaskUsage, UsageUnderClaim};
use crate::{DroppedUsage, ReadError, RecordedUsage, StoreError, Unknown};

const ROWS_OF_A_PAGE: usize = 1_000;
const CANDIDATES_AT_ONCE: u32 = 1_100;

struct Candidate {
    id: i64,
    worker_id: i64,
    began_at_ms: i64,
}

struct Wanted {
    tasks: HashSet<TaskId>,
    claims: HashMap<i64, ClaimsOfWorker>,
}

impl Wanted {
    fn has(&self, row: &Candidate) -> Result<bool, sqlx::Error> {
        let at = time_of(row.began_at_ms)?;
        let claims = self.claims.get(&row.worker_id);
        let held = claims.and_then(|claims| claims.held_at(at));
        Ok(held.is_some_and(|claim| self.tasks.contains(&claim.task)))
    }
}

struct ClaimInFull {
    in_time: ClaimInTime,
    project: String,
    worker_id: i64,
    worker: String,
    brig_worker_version: String,
    kit_hash: String,
}

impl Store {
    pub async fn usage(&self, filter: &UsageFilter) -> Result<Vec<RecordedUsage>, ReadError> {
        let mut transaction = self.reading.begin().await?;
        let wanted = wanted(&mut transaction, filter).await?;
        let ids = ids_of_a_page(&mut transaction, filter, wanted.as_ref()).await?;
        let mut rows = rows(&mut transaction, ids).await?;
        attribute(&mut transaction, &mut rows).await?;
        Ok(rows)
    }

    pub async fn task_usage(&self, task: TaskId) -> Result<TaskUsage, ReadError> {
        let mut transaction = self.reading.begin().await?;
        if !has_task(&mut *transaction, task).await? {
            return Err(Unknown::Task(task).into());
        }
        let ids = query_scalar!(
            r#"SELECT id AS "id!" FROM claims WHERE task_id = ?1"#,
            task.0
        )
        .fetch_all(&mut *transaction)
        .await?;
        let of_task = claims_in_full(&mut transaction, ids).await?;
        let workers: BTreeSet<_> = of_task.values().map(|claim| claim.worker_id).collect();
        let claims = claims_of(&mut transaction, workers).await?;
        let mut usage: BTreeMap<_, _> = of_task
            .into_iter()
            .map(|(id, claim)| {
                let of_claim = UsageUnderClaim {
                    worker_id: claim.worker_id,
                    worker: claim.worker,
                    brig_worker_version: claim.brig_worker_version,
                    kit_hash: claim.kit_hash,
                    usage: UsageOfClaim::of(claim.in_time),
                    missed: Vec::new(),
                };
                (id, of_claim)
            })
            .collect();
        let mut rows = query!(
            r#"SELECT claims.id AS claim_id, usage_rows.worker_id, requested_at_ms, model, effort,
                   skill_name, input_tokens AS "input_tokens: u32",
                   output_tokens AS "output_tokens: u32",
                   cache_read_tokens AS "cache_read_tokens: u32",
                   cache_write_tokens AS "cache_write_tokens: u32",
                   estimate_usd_micros AS "estimate_usd_micros: u32",
                   duration_ms AS "duration_ms: u32"
               FROM claims CROSS JOIN usage_rows ON usage_rows.worker_id = claims.worker_id
                   AND began_at_ms >= claimed_at_ms
                   AND began_at_ms < coalesce(ended_at_ms, 9223372036854775807)
               WHERE claims.task_id = ?1"#,
            task.0
        )
        .fetch(&mut *transaction);
        while let Some(row) = rows.try_next().await? {
            let claims = claims.get(&row.worker_id);
            let request = UsageRow {
                requested_at: time_of(row.requested_at_ms)?,
                session_id: String::new(),
                request_id: String::new(),
                model: row.model,
                effort: row.effort,
                speed: String::new(),
                source: String::new(),
                skill_name: row.skill_name,
                agent_name: None,
                input_tokens: row.input_tokens,
                output_tokens: row.output_tokens,
                cache_read_tokens: row.cache_read_tokens,
                cache_write_tokens: row.cache_write_tokens,
                duration_ms: row.duration_ms,
                estimate_usd_micros: row.estimate_usd_micros,
            };
            let held = claims.and_then(|claims| claims.held_at(request.began_at()));
            if held.is_some_and(|held| held.id.0 == row.claim_id)
                && let Some(of_claim) = usage.get_mut(&row.claim_id)
            {
                of_claim.usage.add(request);
            }
        }
        drop(rows);
        let downtimes = Downtime::between(&runs(&mut transaction).await?);
        for of_claim in usage.values_mut() {
            of_claim.missed = of_claim.usage.claim().missed(&downtimes);
        }
        Ok(TaskUsage {
            claims: usage.into_values().collect(),
        })
    }

    pub async fn dropped_usage(
        &self,
        filter: &UsageFilter,
    ) -> Result<Vec<DroppedUsage>, StoreError> {
        let since = filter.since.map(Timestamp::as_millisecond);
        let project = filter.project.as_ref().map(ProjectName::as_str);
        let task = filter.task.map(|task| task.0);
        query!(
            "SELECT worker_id, workers.name AS worker, failed, count, first_at_ms, last_at_ms
             FROM dropped_usage JOIN workers ON workers.id = worker_id
             WHERE (?1 IS NULL OR last_at_ms >= ?1)
                 AND (?2 IS NULL AND ?3 IS NULL OR worker_id IN
                     (SELECT claims.worker_id FROM claims
                          JOIN tasks ON tasks.id = claims.task_id
                          JOIN projects ON projects.id = tasks.project_id
                      WHERE (?2 IS NULL OR projects.name = ?2) AND (?3 IS NULL OR tasks.id = ?3)))
             ORDER BY worker_id, failed",
            since,
            project,
            task
        )
        .try_map(|row| {
            Ok(DroppedUsage {
                worker_id: row.worker_id,
                worker: row.worker,
                failed: row.failed,
                count: row.count.unsigned_abs(),
                first_at: time_of(row.first_at_ms)?,
                last_at: time_of(row.last_at_ms)?,
            })
        })
        .fetch_all(&self.reading)
        .await
        .map_err(StoreError::Read)
    }
}

async fn wanted(
    connection: &mut SqliteConnection,
    filter: &UsageFilter,
) -> Result<Option<Wanted>, ReadError> {
    let project = match &filter.project {
        None => None,
        Some(name) => {
            let id = project_id(connection, name).await?;
            Some(id.ok_or_else(|| Unknown::Project(name.clone()))?)
        }
    };
    let tasks = match (filter.task, project) {
        (None, None) => return Ok(None),
        (Some(task), _) if !has_task(&mut *connection, task).await? => {
            return Err(Unknown::Task(task).into());
        }
        (Some(task), Some(project)) if !is_in_project(connection, task, project).await? => vec![],
        (Some(task), _) => vec![task.0],
        (None, Some(project)) => {
            query_scalar!(
                r#"SELECT id AS "id!" FROM tasks WHERE project_id = ?1"#,
                project
            )
            .fetch_all(&mut *connection)
            .await?
        }
    };
    let of_tasks = Json(&tasks);
    let workers = query_scalar!(
        "SELECT DISTINCT worker_id FROM claims WHERE task_id IN (SELECT value FROM json_each(?1))",
        of_tasks
    )
    .fetch_all(&mut *connection)
    .await?;
    Ok(Some(Wanted {
        tasks: tasks.into_iter().map(TaskId).collect(),
        claims: claims_of(connection, workers).await?,
    }))
}

async fn ids_of_a_page(
    connection: &mut SqliteConnection,
    filter: &UsageFilter,
    wanted: Option<&Wanted>,
) -> Result<Vec<i64>, sqlx::Error> {
    if wanted.is_some_and(|wanted| wanted.claims.is_empty()) {
        return Ok(Vec::new());
    }
    let mut after = filter.after.unwrap_or(0);
    let mut ids = Vec::new();
    loop {
        let candidates = candidates(connection, filter, after).await?;
        for row in &candidates {
            if wanted.map_or(Ok(true), |wanted| wanted.has(row))? {
                ids.push(row.id);
            }
            if ids.len() == ROWS_OF_A_PAGE {
                return Ok(ids);
            }
            after = row.id;
        }
        if candidates.is_empty() {
            return Ok(ids);
        }
    }
}

async fn candidates(
    connection: &mut SqliteConnection,
    filter: &UsageFilter,
    after: i64,
) -> Result<Vec<Candidate>, sqlx::Error> {
    let since = filter.since.map_or(i64::MIN, Timestamp::as_millisecond);
    let until = filter.until.map_or(i64::MAX, Timestamp::as_millisecond);
    if let Some(task) = filter.task {
        query_as!(
            Candidate,
            r#"SELECT usage_rows.id AS "id!", usage_rows.worker_id,
                   began_at_ms AS "began_at_ms!"
               FROM claims CROSS JOIN usage_rows ON usage_rows.worker_id = claims.worker_id
                   AND began_at_ms >= claimed_at_ms
                   AND began_at_ms < coalesce(ended_at_ms, 9223372036854775807)
               WHERE claims.task_id = ?1 AND usage_rows.id > ?2
                   AND requested_at_ms >= ?3 AND requested_at_ms < ?4
               ORDER BY usage_rows.id LIMIT ?5"#,
            task.0,
            after,
            since,
            until,
            CANDIDATES_AT_ONCE
        )
        .fetch_all(connection)
        .await
    } else {
        query_as!(
            Candidate,
            r#"SELECT id AS "id!", worker_id, began_at_ms AS "began_at_ms!"
               FROM usage_rows
               WHERE id > ?1 AND requested_at_ms >= ?2 AND requested_at_ms < ?3
               ORDER BY id LIMIT ?4"#,
            after,
            since,
            until,
            CANDIDATES_AT_ONCE
        )
        .fetch_all(connection)
        .await
    }
}

async fn rows(
    connection: &mut SqliteConnection,
    ids: Vec<i64>,
) -> Result<Vec<RecordedUsage>, sqlx::Error> {
    let ids = Json(ids);
    query!(
        r#"SELECT usage_rows.id, worker_id, workers.name AS worker,
               repositories.name AS "repository?", brig_worker_version, kit_hash, requested_at_ms,
               arrived_at_ms, session_id, request_id, model, effort, speed, source, skill_name,
               agent_name, input_tokens AS "input_tokens: u32",
               output_tokens AS "output_tokens: u32",
               cache_read_tokens AS "cache_read_tokens: u32",
               cache_write_tokens AS "cache_write_tokens: u32", duration_ms AS "duration_ms: u32",
               estimate_usd_micros AS "estimate_usd_micros: u32"
           FROM usage_rows JOIN workers ON workers.id = worker_id
               LEFT JOIN repositories ON repositories.id = workers.repository_id
           WHERE usage_rows.id IN (SELECT value FROM json_each(?1))
           ORDER BY usage_rows.id"#,
        ids
    )
    .try_map(|row| {
        Ok(RecordedUsage {
            id: row.id,
            worker_id: row.worker_id,
            worker: row.worker,
            arrived_at: time_of(row.arrived_at_ms)?,
            row: UsageRow {
                requested_at: time_of(row.requested_at_ms)?,
                session_id: row.session_id,
                request_id: row.request_id,
                model: row.model,
                effort: row.effort,
                speed: row.speed,
                source: row.source,
                skill_name: row.skill_name,
                agent_name: row.agent_name,
                input_tokens: row.input_tokens,
                output_tokens: row.output_tokens,
                cache_read_tokens: row.cache_read_tokens,
                cache_write_tokens: row.cache_write_tokens,
                duration_ms: row.duration_ms,
                estimate_usd_micros: row.estimate_usd_micros,
            },
            project: None,
            task: None,
            repository: row.repository,
            spent_on: SpentOn::bucket(UsagePlace::NoTaskHeld),
            brig_worker_version: row.brig_worker_version,
            kit_hash: row.kit_hash,
        })
    })
    .fetch_all(connection)
    .await
}

async fn attribute(
    connection: &mut SqliteConnection,
    rows: &mut [RecordedUsage],
) -> Result<(), sqlx::Error> {
    let workers: BTreeSet<_> = rows.iter().map(|row| row.worker_id).collect();
    let claims = claims_of(connection, workers).await?;
    let held = |row: &RecordedUsage| claims.get(&row.worker_id)?.held_at(row.row.began_at());
    let ids: BTreeSet<_> = rows
        .iter()
        .filter_map(held)
        .map(|claim| claim.id.0)
        .collect();
    let in_full = claims_in_full(connection, ids).await?;
    for row in rows {
        let id = held(row).map(|claim| claim.id.0);
        let Some(claim) = id.and_then(|id| in_full.get(&id)) else {
            continue;
        };
        row.task = Some(claim.in_time.task);
        row.spent_on = claim.in_time.spent_on(row.row.began_at());
        row.project = Some(claim.project.clone());
        row.brig_worker_version
            .clone_from(&claim.brig_worker_version);
        row.kit_hash.clone_from(&claim.kit_hash);
    }
    Ok(())
}

async fn claims_of(
    connection: &mut SqliteConnection,
    workers: impl IntoIterator<Item = i64>,
) -> Result<HashMap<i64, ClaimsOfWorker>, sqlx::Error> {
    let workers = Json(Vec::from_iter(workers));
    let claims = query!(
        r#"SELECT id AS "id!", worker_id, task_id, claimed_at_ms, ended_at_ms FROM claims
           WHERE worker_id IN (SELECT value FROM json_each(?1))"#,
        workers
    )
    .try_map(|row| {
        let ended_at = row.ended_at_ms.map(time_of).transpose()?;
        let (id, task) = (ClaimId(row.id), TaskId(row.task_id));
        let claim = ClaimInTime::new(id, task, time_of(row.claimed_at_ms)?, ended_at);
        Ok((row.worker_id, claim))
    })
    .fetch_all(connection)
    .await?;
    let mut by_worker: HashMap<_, Vec<_>> = HashMap::new();
    for (worker, claim) in claims {
        by_worker.entry(worker).or_default().push(claim);
    }
    let by_worker = by_worker.into_iter();
    Ok(by_worker
        .map(|(worker, claims)| (worker, ClaimsOfWorker::new(claims)))
        .collect())
}

async fn claims_in_full(
    connection: &mut SqliteConnection,
    ids: impl IntoIterator<Item = i64>,
) -> Result<BTreeMap<i64, ClaimInFull>, sqlx::Error> {
    let ids = Json(Vec::from_iter(ids));
    let mut moves = moves_of(connection, &ids).await?;
    query!(
        r#"SELECT claims.id AS "id!", task_id, worker_id, claimed_at_ms, ended_at_ms,
               projects.name AS project, workers.name AS worker, claims.brig_worker_version,
               claims.kit_hash
           FROM claims JOIN tasks ON tasks.id = task_id
               JOIN projects ON projects.id = tasks.project_id
               JOIN workers ON workers.id = worker_id
           WHERE claims.id IN (SELECT value FROM json_each(?1))"#,
        ids
    )
    .try_map(|row| {
        let ended_at = row.ended_at_ms.map(time_of).transpose()?;
        let (id, task) = (ClaimId(row.id), TaskId(row.task_id));
        let claim = ClaimInTime::new(id, task, time_of(row.claimed_at_ms)?, ended_at);
        let claim = ClaimInFull {
            in_time: claim.with_moves(moves.remove(&row.id).unwrap_or_default()),
            project: row.project,
            worker_id: row.worker_id,
            worker: row.worker,
            brig_worker_version: row.brig_worker_version,
            kit_hash: row.kit_hash,
        };
        Ok((row.id, claim))
    })
    .fetch_all(connection)
    .await
    .map(|claims| claims.into_iter().collect())
}

async fn moves_of(
    connection: &mut SqliteConnection,
    claims: &Json<Vec<i64>>,
) -> Result<HashMap<i64, Vec<AcceptedMove>>, sqlx::Error> {
    let accepted = query!(
        r#"SELECT claim_id, moves.kind, change_key, round AS "round: u32", accepted_at_ms,
               recommendation, made_at_ms AS "decided_at_ms?"
           FROM moves LEFT JOIN decisions ON verdict_id = moves.id
           WHERE claim_id IN (SELECT value FROM json_each(?1))
           ORDER BY moves.id"#,
        claims
    )
    .try_map(|row| {
        let recommendation = row.recommendation.map(|word| word.parse());
        let recommendation = recommendation.transpose().map_err(undecodable)?;
        let accepted = AcceptedMove {
            kind: row.kind.parse::<Move>().map_err(undecodable)?,
            change: row
                .change_key
                .map(ChangeKey::try_from)
                .transpose()
                .map_err(undecodable)?,
            round: row.round,
            accepted_at: time_of(row.accepted_at_ms)?,
            asks_for_review: recommendation == Some(Recommendation::ReviewFirst),
            decided_at: row.decided_at_ms.map(time_of).transpose()?,
        };
        Ok((row.claim_id, accepted))
    })
    .fetch_all(connection)
    .await?;
    let mut by_claim: HashMap<_, Vec<_>> = HashMap::new();
    for (claim, accepted) in accepted {
        by_claim.entry(claim).or_default().push(accepted);
    }
    Ok(by_claim)
}

async fn runs(connection: &mut SqliteConnection) -> Result<Vec<CoordinatorRun>, sqlx::Error> {
    query!(
        r#"SELECT started_at_ms,
               max(last_alive_at_ms, coalesce((SELECT max(woke_at_ms) FROM coordinator_wakes
                                               WHERE run_id = coordinator_runs.id), 0))
                   AS "last_alive_at_ms!: i64"
           FROM coordinator_runs ORDER BY id"#
    )
    .try_map(|row| {
        Ok(CoordinatorRun {
            started_at: time_of(row.started_at_ms)?,
            last_alive_at: time_of(row.last_alive_at_ms)?,
        })
    })
    .fetch_all(connection)
    .await
}
