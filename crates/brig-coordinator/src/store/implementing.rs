use brig_domain::{
    BuiltChange, ChangeKey, CommitId, MatchedPath, MoveValues, NewMove, TaskId, WatchedPath,
    WatchedPaths, cut_files,
};
use brig_proto::worker::{Refusal, RefusalReason};
use jiff::Timestamp;
use sqlx::sqlite::SqliteConnection;
use sqlx::types::Json;
use sqlx::{query, query_scalar};

use super::Store;
use super::claims::holding;
use super::moves::{check, insert, last_move, undecodable};
use super::stuck::end_being_stuck;
use crate::claims::WorkerCallError;
use crate::git::{Fetched, GitError, MOST_FETCHED_FOR_A_CLAIM};
use crate::implementing::{Begun, Implemented, ToFetch, not_fetched};

impl Store {
    pub async fn begin_implement(
        &self,
        worker: i64,
        made: &NewMove,
        at: Timestamp,
    ) -> Result<Begun, WorkerCallError> {
        let mut call = self.begin_call_about(made.task, worker, at).await?;
        let last = last_move(&mut call.transaction, worker, made.task).await?;
        let held = holding(call.held.as_ref(), made.task)?;
        if let Some(last) = last.as_ref().filter(|last| made.repeats(last)) {
            let implemented = implemented(&mut call.transaction, held.claim, last).await?;
            call.transaction.commit().await?;
            return Ok(Begun::Accepted(implemented));
        }
        let base = check(&mut call.transaction, held, last.as_ref(), made).await?;
        let of_worker = query!("SELECT name, checkout FROM workers WHERE id = ?1", worker)
            .fetch_one(&mut *call.transaction)
            .await?;
        let fetched_bytes =
            query_scalar!("SELECT fetched_bytes FROM claims WHERE id = ?1", held.claim)
                .fetch_one(&mut *call.transaction)
                .await?;
        let fetched_bytes = u64::try_from(fetched_bytes).unwrap_or_default();
        Ok(Begun::ToFetch(ToFetch {
            room: MOST_FETCHED_FOR_A_CLAIM.saturating_sub(fetched_bytes),
            base: base.ok_or(sqlx::Error::RowNotFound)?,
            worker_name: of_worker.name,
            checkout: of_worker.checkout.ok_or(sqlx::Error::RowNotFound)?.into(),
        }))
    }

    pub async fn finish_implement(
        &self,
        worker: i64,
        made: &NewMove,
        fetched: &Fetched,
        at: Timestamp,
        keep: impl Future<Output = Result<(), GitError>>,
    ) -> Result<Implemented, WorkerCallError> {
        let mut call = self.begin_call_about(made.task, worker, at).await?;
        let last = last_move(&mut call.transaction, worker, made.task).await?;
        let held = holding(call.held.as_ref(), made.task)?;
        let claim = held.claim;
        if let Some(last) = last.as_ref().filter(|last| made.repeats(last)) {
            let implemented = implemented(&mut call.transaction, claim, last).await?;
            call.transaction.commit().await?;
            return Ok(implemented);
        }
        check(&mut call.transaction, held, last.as_ref(), made).await?;
        let MoveValues::Implement(built) = &made.values else {
            return Err(sqlx::Error::RowNotFound.into());
        };
        let watched = watched_paths_of(&mut call.transaction, made.task).await?;
        let matched = watched.matched_in(&fetched.files).map_err(undecodable)?;
        let id = insert(&mut call.transaction, made, claim, at).await?;
        record(&mut call.transaction, claim, built, fetched).await?;
        for path in &matched {
            record_match(&mut call.transaction, claim, &built.change, path, id).await?;
        }
        end_being_stuck(&mut call.transaction, claim, at).await?;
        let implemented = implemented(&mut call.transaction, claim, made).await?;
        keep.await
            .map_err(|error| not_fetched(made.task, &error).about(made.task))?;
        call.transaction.commit().await?;
        Ok(implemented)
    }
}

pub async fn base_of(
    connection: &mut SqliteConnection,
    claim: i64,
    built: &BuiltChange,
) -> Result<Result<CommitId, Refusal>, sqlx::Error> {
    let key = built.change.as_str();
    let found = query!(
        r#"SELECT below.key AS "below?", below.head
           FROM changes LEFT JOIN changes AS below
               ON below.claim_id = changes.claim_id AND below.position = changes.position - 1
           WHERE changes.claim_id = ?1 AND changes.key = ?2"#,
        claim,
        key
    )
    .fetch_optional(connection)
    .await?;
    let Some(found) = found else {
        return Ok(Err(
            Refusal::from(RefusalReason::NoSuchChange).naming("change")
        ));
    };
    let Some(below) = found.below else {
        let base = built.base.clone();
        return Ok(base.ok_or_else(|| Refusal::from(RefusalReason::NoBase).naming("base")));
    };
    let Some(head) = found.head else {
        let reason = RefusalReason::ChangeBelowNotImplemented;
        return Ok(Err(Refusal::from(reason).of_change(below)));
    };
    let head: CommitId = head.parse().map_err(undecodable)?;
    if built.base.as_ref().is_some_and(|base| *base != head) {
        let refusal = Refusal::from(RefusalReason::BaseNotTheHeadBelow);
        return Ok(Err(refusal.naming("base").of_change(below)));
    }
    Ok(Ok(head))
}

async fn watched_paths_of(
    connection: &mut SqliteConnection,
    task: TaskId,
) -> Result<WatchedPaths, sqlx::Error> {
    query!(
        r#"SELECT watched_paths AS "own: Json<Vec<WatchedPath>>",
               default_watched_paths_off AS "switched_off: Json<Vec<String>>"
           FROM repositories JOIN tasks ON tasks.repository_id = repositories.id
           WHERE tasks.id = ?1"#,
        task.0
    )
    .map(|row| WatchedPaths {
        own: row.own.0,
        switched_off: row.switched_off.0,
    })
    .fetch_one(connection)
    .await
}

async fn record(
    connection: &mut SqliteConnection,
    claim: i64,
    built: &BuiltChange,
    fetched: &Fetched,
) -> Result<(), sqlx::Error> {
    let bytes = i64::try_from(fetched.bytes).unwrap_or(i64::MAX);
    query!(
        "UPDATE claims SET fetched_bytes = fetched_bytes + ?1 WHERE id = ?2",
        bytes,
        claim
    )
    .execute(&mut *connection)
    .await?;
    let base = built.base.as_ref().map(CommitId::as_str);
    let (head, key) = (built.head.as_str(), built.change.as_str());
    query!(
        "UPDATE changes SET base = ?1, head = ?2, fingerprint = ?3
         WHERE claim_id = ?4 AND key = ?5",
        base,
        head,
        fetched.fingerprint,
        claim,
        key
    )
    .execute(connection)
    .await?;
    Ok(())
}

async fn record_match(
    connection: &mut SqliteConnection,
    claim: i64,
    change: &ChangeKey,
    path: &MatchedPath,
    id: i64,
) -> Result<(), sqlx::Error> {
    let key = change.as_str();
    let earlier = query!(
        r#"SELECT all_files AS "files: Json<Vec<String>>", all_matches FROM watched_path_matches
           WHERE claim_id = ?1 AND change_key = ?2 AND pattern = ?3"#,
        claim,
        key,
        path.pattern
    )
    .fetch_optional(&mut *connection)
    .await?;
    let mut all = path.clone();
    if let Some(earlier) = earlier {
        let matches = u64::try_from(earlier.all_matches).unwrap_or_default();
        all.add_earlier(earlier.files.0, matches);
    }
    let (files, all_files) = (Json(&path.files), Json(&all.files));
    let matches = i64::try_from(path.matches).unwrap_or(i64::MAX);
    let all_matches = i64::try_from(all.matches).unwrap_or(i64::MAX);
    query!(
        "INSERT INTO watched_path_matches
             (claim_id, change_key, pattern, label, files, matches, move_id, all_files,
              all_matches)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
         ON CONFLICT (claim_id, change_key, pattern)
         DO UPDATE SET label = excluded.label, files = excluded.files,
             matches = excluded.matches, move_id = excluded.move_id,
             all_files = excluded.all_files, all_matches = excluded.all_matches",
        claim,
        key,
        path.pattern,
        path.label,
        files,
        matches,
        id,
        all_files,
        all_matches
    )
    .execute(connection)
    .await?;
    Ok(())
}

async fn implemented(
    connection: &mut SqliteConnection,
    claim: i64,
    last: &NewMove,
) -> Result<Implemented, sqlx::Error> {
    let base = match &last.values {
        MoveValues::Implement(built) => built.base.clone(),
        MoveValues::Plan(_) | MoveValues::Report => None,
    };
    let stage_change = query_scalar!(
        "SELECT key FROM changes WHERE claim_id = ?1 ORDER BY position LIMIT 1",
        claim
    )
    .fetch_one(&mut *connection)
    .await?;
    let watched_paths = query!(
        r#"SELECT pattern, label, files AS "files: Json<Vec<String>>", matches
           FROM watched_path_matches
           WHERE move_id = (SELECT max(id) FROM moves WHERE claim_id = ?1) ORDER BY id"#,
        claim
    )
    .map(|row| MatchedPath {
        pattern: row.pattern,
        label: row.label,
        files: row.files.0,
        matches: u64::try_from(row.matches).unwrap_or_default(),
    })
    .fetch_all(connection)
    .await?;
    Ok(Implemented {
        base: base.ok_or(sqlx::Error::RowNotFound)?,
        stage_change,
        watched_paths,
    })
}

pub async fn matches_on(
    connection: &mut SqliteConnection,
    claim: i64,
    change: &str,
) -> Result<Vec<MatchedPath>, sqlx::Error> {
    let mut matched = query!(
        r#"SELECT pattern, label, all_files AS "files: Json<Vec<String>>", all_matches AS matches
           FROM watched_path_matches WHERE claim_id = ?1 AND change_key = ?2 ORDER BY id"#,
        claim,
        change
    )
    .map(|row| MatchedPath {
        pattern: row.pattern,
        label: row.label,
        files: row.files.0,
        matches: u64::try_from(row.matches).unwrap_or_default(),
    })
    .fetch_all(connection)
    .await?;
    cut_files(&mut matched);
    Ok(matched)
}
