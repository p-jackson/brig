use std::collections::{BTreeMap, HashMap};

use brig_domain::{
    ChangeProgress, ChangeValues, ChecksRound, CommitId, DecisionKind, DroppedChange, Examination,
    LastVerdict, Move, Outcome, Progress, RecordedCommits, Review, Reviewer, TaskKind,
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
    let marked = marked_progress_of(connection, claim, kind).await?;
    Ok(marked.map(|(progress, _)| progress))
}

pub async fn marked_progress_of(
    connection: &mut SqliteConnection,
    claim: i64,
    kind: TaskKind,
) -> Result<Option<(Progress, BTreeMap<Examination, Outcome>)>, sqlx::Error> {
    let last = query!(
        r#"SELECT kind, recommendation,
               (SELECT decisions.kind FROM decisions WHERE verdict_id = moves.id) AS answer
           FROM moves WHERE claim_id = ?1 ORDER BY id DESC LIMIT 1"#,
        claim
    )
    .fetch_optional(&mut *connection)
    .await?;
    let (mut made, mut verdict) = (None, None);
    if let Some(last) = last {
        made = Some(last.kind.parse::<Move>().map_err(undecodable)?);
        if let Some(recommendation) = last.recommendation {
            verdict = Some(LastVerdict {
                recommendation: recommendation.parse().map_err(undecodable)?,
                answer: answer_in(last.answer.as_deref())?,
            });
        }
    }
    let changes = changes_of_claim(connection, claim).await?;
    let progress = Progress::of(kind, made, verdict, &changes);
    Ok(progress.map(|progress| {
        let marks = progress.marks(&changes);
        (progress, marks)
    }))
}

pub fn answer_in(stored: Option<&str>) -> Result<Option<DecisionKind>, sqlx::Error> {
    let answer = stored.map(|kind| kind.parse().map_err(undecodable));
    answer.transpose()
}

pub async fn changes_of_claim(
    connection: &mut SqliteConnection,
    claim: i64,
) -> Result<Vec<ChangeProgress>, sqlx::Error> {
    let rows = query!(
        r#"SELECT key, declared AS "declared: Json<ChangeValues>", base, head, fingerprint,
               (SELECT was_found FROM checked_bases
                WHERE claim_id = changes.claim_id AND base = changes.base)
                   AS "was_base_found: bool",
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
                let is_to_be_found = head_below.is_none() && is_on_what_is_below;
                Some(RecordedCommits {
                    is_base_unchecked: is_to_be_found && row.was_base_found != Some(true),
                    was_base_looked_for: row.was_base_found.is_some(),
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
               round AS "round!: u32",
               EXISTS (SELECT 1 FROM decisions JOIN moves AS verdicts ON verdicts.id = verdict_id
                       WHERE verdicts.claim_id = ?1 AND verdict_id > moves.id
                           AND decisions.kind = 'send-back')
                   AS "is_before_send_back!: bool"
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
            is_before_send_back: row.is_before_send_back,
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

#[cfg(test)]
mod tests {
    use brig_domain::{NewApproval, TaskId};
    use brig_proto::worker::ChecksResult;

    use super::*;
    use crate::implementing::tests::Building;
    use crate::verdicts::tests::{REVIEW_FIRST, says};

    #[tokio::test]
    async fn an_approval_does_not_start_the_rounds_again() {
        let building = Building::of(&["schema"]).await;
        let head = building.commits(&[("a", "a\n")]);
        building.implement_first(&head).await.unwrap();
        for _ in 0..2 {
            let failed = building.check("schema", &head, ChecksResult::Fail).await;
            failed.unwrap();
        }
        let changes = vec![says("schema", Some(&head))];
        building.recommends(REVIEW_FIRST, changes).await.unwrap();
        let approval = NewApproval {
            task: TaskId(building.task),
            verdict: building.verdict().await.unwrap().id,
        };
        let approved = building.coordinator().approve(&approval).await;
        approved.unwrap();
        let pool = building.coordinator().store.pool();
        let mut connection = pool.acquire().await.unwrap();
        let changes = changes_of_claim(&mut connection, 1).await.unwrap();
        assert_eq!(changes[0].round(), Some(2));
    }
}
