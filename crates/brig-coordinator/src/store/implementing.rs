use brig_domain::{
    BuiltChange, ChangeKey, ChangeProgress, CommitId, MatchedPath, Move, MoveValues, NewMove,
    TaskId, WatchedPath, WatchedPaths, cut_files,
};
use brig_proto::worker::{Refusal, RefusalReason};
use jiff::Timestamp;
use sqlx::query;
use sqlx::sqlite::SqliteConnection;
use sqlx::types::Json;

use super::Store;
use super::bases::{known_starts, record_checked_base};
use super::claims::{Held, holding};
use super::decisions::sent_back;
use super::moves::{LastMove, after_a_send_back, check, insert, last_move, undecodable};
use super::progress::progress_of;
use super::reports::source_of;
use super::stuck::end_being_stuck;
use crate::claims::WorkerCallError;
use crate::git::{Fetched, GitError};
use crate::implementing::{
    Begun, EarlierBuild, Implemented, ToFetch, base_below, not_fetched, refused,
};
use crate::waiting::StuckEnd;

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
        if let Some(last) = last.as_ref().filter(|last| last.is_repeated_by(made)) {
            let implemented = implemented(&mut call.transaction, held, &last.made).await?;
            call.transaction.commit().await?;
            return Ok(Begun::Accepted(implemented));
        }
        let allowed = check(&mut call.transaction, held, last.as_ref(), made).await?;
        let source = source_of(&mut call.transaction, held, worker).await?;
        let builds = builds(&mut call.transaction, held.claim).await?;
        let (own_builds, builds_of_others) = builds
            .into_iter()
            .partition(|build| Some(&build.change) == made.change());
        let known_starts = known_starts(&mut call.transaction, held.claim, held.task).await?;
        let sent_back = sent_back(&mut call.transaction, held.claim).await?;
        Ok(Begun::ToFetch(ToFetch {
            feedback: sent_back.map(|sent_back| sent_back.feedback),
            verdict: last.as_ref().and_then(LastMove::standing_verdict),
            source: source.ok_or(sqlx::Error::RowNotFound)?,
            is_lowest: allowed.is_lowest,
            known_starts,
            builds_of_others,
            own_builds,
            base: allowed.base.ok_or(sqlx::Error::RowNotFound)?,
            accepted_next: allowed.accepted_next,
        }))
    }

    pub async fn count_fetched(&self, claim: i64, bytes: u64) -> Result<(), WorkerCallError> {
        let bytes = i64::try_from(bytes).unwrap_or(i64::MAX);
        let mut change = self.begin_change().await?;
        query!(
            "UPDATE claims SET fetched_bytes = fetched_bytes + ?1, has_fetched = 1 WHERE id = ?2",
            bytes,
            claim
        )
        .execute(&mut *change)
        .await?;
        change.commit().await?;
        Ok(())
    }

    pub async fn finish_implement(
        &self,
        worker: i64,
        made: &NewMove,
        found: &ToFetch,
        fetched: &Fetched<'_>,
        at: Timestamp,
        keep: impl Future<Output = Result<(), GitError>>,
    ) -> Result<Implemented, WorkerCallError> {
        let mut call = self.begin_call_about(made.task, worker, at).await?;
        let last = last_move(&mut call.transaction, worker, made.task).await?;
        let held = holding(call.held.as_ref(), made.task)?;
        let claim = held.claim;
        if let Some(last) = last.as_ref().filter(|last| last.is_repeated_by(made)) {
            let implemented = implemented(&mut call.transaction, held, &last.made).await?;
            call.transaction.commit().await?;
            return Ok(implemented);
        }
        check(&mut call.transaction, held, last.as_ref(), made).await?;
        let made = &made.on(&found.base);
        let allowed = check(&mut call.transaction, held, last.as_ref(), made).await?;
        let sent_back = sent_back(&mut call.transaction, claim).await?;
        let unanswered = sent_back.filter(|sent_back| !sent_back.is_taken_up);
        let feedback = unanswered.map(|sent_back| sent_back.feedback);
        if let Some(feedback) = feedback.filter(|_| feedback != found.feedback) {
            let refusal = after_a_send_back(feedback);
            let refusal = refusal.accepting(allowed.accepted_next.iter().copied());
            return Err(WorkerCallError::from(refusal).about(made.task));
        }
        let verdict = last.as_ref().and_then(LastMove::standing_verdict);
        if verdict.is_some() && verdict != found.verdict {
            let reason = RefusalReason::VerdictAccepted;
            return Err(refused(made.task, reason, &allowed.accepted_next));
        }
        if allowed.is_lowest && !found.is_lowest {
            is_not_on_what_was_below(found)
                .map_err(|refusal| WorkerCallError::from(*refusal).about(made.task))?;
        }
        let MoveValues::Implement(built) = &made.values else {
            return Err(sqlx::Error::RowNotFound.into());
        };
        let watched = watched_paths_of(&mut call.transaction, made.task).await?;
        let matched = watched.matched_in(&fetched.files).map_err(undecodable)?;
        let id = insert(&mut call.transaction, made, claim, None, &[], at).await?;
        record(&mut call.transaction, claim, built, fetched).await?;
        if let Some(was_found) = fetched.was_base_found {
            record_checked_base(&mut call.transaction, claim, &found.base, was_found).await?;
        }
        for path in &matched {
            record_match(&mut call.transaction, claim, &built.change, path, id).await?;
        }
        end_being_stuck(&mut call.transaction, claim, StuckEnd::Worker, at).await?;
        let implemented = implemented(&mut call.transaction, held, made).await?;
        keep.await.map_err(|error| {
            let reason = not_fetched(made.task, &error);
            refused(made.task, reason, &allowed.accepted_next)
        })?;
        call.transaction.commit().await?;
        Ok(implemented)
    }
}

fn is_not_on_what_was_below(found: &ToFetch) -> Result<(), Box<Refusal>> {
    let builds = &found.builds_of_others;
    let below = builds.iter().find(|build| build.head == found.base);
    match below {
        Some(below) if *base_below(&found.base, builds) != found.base => {
            let refusal = found.base_holds(below);
            Err(Box::new(
                refusal.accepting(found.accepted_next.iter().copied()),
            ))
        }
        _ => Ok(()),
    }
}

async fn builds(
    connection: &mut SqliteConnection,
    claim: i64,
) -> Result<Vec<EarlierBuild>, sqlx::Error> {
    let implement = Move::Implement.as_str();
    query!(
        r#"SELECT change_key AS "change!", base AS "base!", head AS "head!" FROM moves
           WHERE claim_id = ?1 AND kind = ?2 ORDER BY id DESC"#,
        claim,
        implement
    )
    .try_map(|row| {
        Ok(EarlierBuild {
            change: row.change.try_into().map_err(undecodable)?,
            base: row.base.parse().map_err(undecodable)?,
            head: row.head.parse().map_err(undecodable)?,
        })
    })
    .fetch_all(connection)
    .await
}

pub fn base_of(changes: &[ChangeProgress], built: &BuiltChange) -> Result<CommitId, Box<Refusal>> {
    let position = changes
        .iter()
        .position(|change| change.key == built.change)
        .ok_or_else(|| Refusal::from(RefusalReason::NoSuchChange).naming("change"))?;
    let below = position.checked_sub(1).and_then(|below| changes.get(below));
    let Some(below) = below else {
        let base = built.base.clone();
        return base.ok_or_else(|| Refusal::from(RefusalReason::NoBase).naming("base").into());
    };
    let key = below.key.as_str();
    let head = below.commits.as_ref().map(|commits| &commits.head);
    let head = head.ok_or_else(|| below_is_not_implemented(below))?;
    if built.base.as_ref().is_some_and(|base| base != head) {
        let refusal = Refusal::from(RefusalReason::BaseNotTheHeadBelow);
        return Err(refusal.naming("base").of_change(key).into());
    }
    Ok(head.clone())
}

pub fn below_is_not_implemented(below: &ChangeProgress) -> Refusal {
    let refusal = Refusal::from(RefusalReason::ChangeBelowNotImplemented);
    refusal.of_change(below.key.as_str())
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
    fetched: &Fetched<'_>,
) -> Result<(), sqlx::Error> {
    let base = built.base.as_ref().map(CommitId::as_str);
    let (head, key) = (built.head.as_str(), built.change.as_str());
    let size = fetched.size;
    let [files, not_counted, added, removed] = [
        size.files,
        size.files_not_counted,
        size.lines_added,
        size.lines_removed,
    ]
    .map(|count| i64::try_from(count).unwrap_or(i64::MAX));
    query!(
        "UPDATE changes SET base = ?1, head = ?2, fingerprint = ?3,
             files_changed = ?6, lines_added = ?7, lines_removed = ?8, files_not_counted = ?9,
             built_as_lowest = NOT EXISTS
                 (SELECT 1 FROM changes AS below
                  WHERE below.claim_id = changes.claim_id AND below.dropped_by IS NULL
                      AND below.position < changes.position)
         WHERE claim_id = ?4 AND key = ?5",
        base,
        head,
        fetched.fingerprint,
        claim,
        key,
        files,
        added,
        removed,
        not_counted
    )
    .execute(&mut *connection)
    .await?;
    query!(
        "UPDATE changes SET built_as_lowest = 0
         WHERE claim_id = ?1 AND key <> ?2
             AND (SELECT built_as_lowest FROM changes WHERE claim_id = ?1 AND key = ?2)",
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
    held: &Held,
    last: &NewMove,
) -> Result<Implemented, sqlx::Error> {
    let claim = held.claim;
    let base = match &last.values {
        MoveValues::Implement(built) => built.base.clone(),
        _ => None,
    };
    let progress = progress_of(connection, claim, held.kind).await?;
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
        progress: progress.ok_or(sqlx::Error::RowNotFound)?,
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
