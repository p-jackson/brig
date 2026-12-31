use std::collections::{BTreeMap, HashMap};

use brig_domain::{
    ChangeProgress, ChangeValues, ChecksRound, CommitId, DroppedChange, Move, Progress,
    RecordedCommits, Review, Reviewer, TaskKind,
};
use sqlx::query;
use sqlx::sqlite::SqliteConnection;
use sqlx::types::Json;

use super::moves::undecodable;

pub async fn progress_of(
    connection: &mut SqliteConnection,
    claim: i64,
    kind: TaskKind,
) -> Result<Option<Progress>, sqlx::Error> {
    let last = query!(
        "SELECT kind, recommendation FROM moves WHERE claim_id = ?1 ORDER BY id DESC LIMIT 1",
        claim
    )
    .fetch_optional(&mut *connection)
    .await?;
    let (last, recommendation) = last.map(|last| (last.kind, last.recommendation)).unzip();
    let last = last.map(|kind| kind.parse::<Move>().map_err(undecodable));
    let recommendation = recommendation.flatten();
    let recommendation = recommendation.map(|word| word.parse().map_err(undecodable));
    let changes = changes_of_claim(connection, claim).await?;
    Ok(Progress::of(
        kind,
        last.transpose()?,
        recommendation.transpose()?,
        &changes,
    ))
}

pub async fn changes_of_claim(
    connection: &mut SqliteConnection,
    claim: i64,
) -> Result<Vec<ChangeProgress>, sqlx::Error> {
    let rows = query!(
        r#"SELECT key, declared AS "declared: Json<ChangeValues>", base, head, fingerprint,
               built_as_lowest AS "built_as_lowest: bool",
               EXISTS (SELECT 1 FROM watched_path_matches
                       WHERE claim_id = changes.claim_id AND change_key = changes.key)
                   AS "is_watched!: bool"
           FROM changes WHERE claim_id = ?1 AND dropped_by IS NULL ORDER BY position"#,
        claim
    )
    .fetch_all(&mut *connection)
    .await?;
    let mut checks = last_checks(connection, claim).await?;
    let mut reviews = last_reviews(connection, claim).await?;
    let mut changes = Vec::with_capacity(rows.len());
    let mut head_below: Option<Option<CommitId>> = None;
    for row in rows {
        let commits = match row.base.zip(row.head) {
            None => None,
            Some((base, head)) => {
                let base = base.parse().map_err(undecodable)?;
                let is_on_what_is_below = match &head_below {
                    None => row.built_as_lowest,
                    Some(head) => head.as_ref() == Some(&base),
                };
                Some(RecordedCommits {
                    is_due_again: !is_on_what_is_below,
                    base,
                    head: head.parse().map_err(undecodable)?,
                    fingerprint: row.fingerprint.unwrap_or_default(),
                })
            }
        };
        head_below = Some(commits.as_ref().map(|commits| commits.head.clone()));
        changes.push(ChangeProgress {
            checks: checks.remove(&row.key),
            reviews: reviews.remove(&row.key).unwrap_or_default(),
            key: row.key.try_into().map_err(undecodable)?,
            values: row.declared.0,
            is_watched: row.is_watched,
            commits,
        });
    }
    Ok(changes)
}

pub async fn dropped_of_claim(
    connection: &mut SqliteConnection,
    claim: i64,
) -> Result<Vec<DroppedChange>, sqlx::Error> {
    query!(
        r#"SELECT key, declared AS "declared: Json<ChangeValues>",
               EXISTS (SELECT 1 FROM watched_path_matches
                       WHERE claim_id = changes.claim_id AND change_key = changes.key)
                   AS "is_watched!: bool"
           FROM changes WHERE claim_id = ?1 AND dropped_by IS NOT NULL
           ORDER BY dropped_by, position"#,
        claim
    )
    .try_map(|row| {
        Ok(DroppedChange {
            key: row.key.try_into().map_err(undecodable)?,
            values: row.declared.0,
            is_watched: row.is_watched,
        })
    })
    .fetch_all(connection)
    .await
}

async fn last_checks(
    connection: &mut SqliteConnection,
    claim: i64,
) -> Result<HashMap<String, ChecksRound>, sqlx::Error> {
    let checks = Move::Checks.as_str();
    query!(
        r#"SELECT change_key AS "change!", head AS "commit!", checks_result AS "result!",
               round AS "round!: u32"
           FROM moves WHERE id IN
               (SELECT max(id) FROM moves WHERE claim_id = ?1 AND kind = ?2 GROUP BY change_key)"#,
        claim,
        checks
    )
    .try_map(|row| {
        let checks = ChecksRound {
            commit: row.commit.parse().map_err(undecodable)?,
            result: row.result.parse().map_err(undecodable)?,
            round: row.round,
        };
        Ok((row.change, checks))
    })
    .fetch_all(connection)
    .await
    .map(|checks| checks.into_iter().collect())
}

async fn last_reviews(
    connection: &mut SqliteConnection,
    claim: i64,
) -> Result<HashMap<String, BTreeMap<Reviewer, Review>>, sqlx::Error> {
    let rows = query!(
        r#"SELECT moves.change_key AS "change!", moves.round AS "round!: u32",
               moves.reviewed_fingerprint AS "fingerprint!",
               moves.reviewed_values AS "values!: Json<ChangeValues>",
               reviews.reviewer, reviews.result
           FROM moves JOIN reviews ON reviews.move_id = moves.id
           WHERE moves.id IN
               (SELECT max(moves.id) FROM moves JOIN reviews ON reviews.move_id = moves.id
                WHERE moves.claim_id = ?1 GROUP BY moves.change_key, reviews.reviewer)
           ORDER BY moves.id"#,
        claim
    )
    .fetch_all(connection)
    .await?;
    let mut last: HashMap<String, BTreeMap<Reviewer, Review>> = HashMap::new();
    for row in rows {
        let review = Review {
            result: row.result.parse().map_err(undecodable)?,
            round: row.round,
            fingerprint: row.fingerprint,
            values: row.values.0,
        };
        let reviewer = row.reviewer.parse().map_err(undecodable)?;
        last.entry(row.change).or_default().insert(reviewer, review);
    }
    Ok(last)
}
