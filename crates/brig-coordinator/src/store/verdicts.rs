use std::collections::BTreeMap;

use brig_domain::{AttachmentId, CausesOfChange, ChangeInVerdict, ChangeKey, TaskId, VerdictId};
use sqlx::sqlite::SqliteConnection;
use sqlx::types::Json;
use sqlx::{query, query_scalar};

use super::moves::undecodable;
use crate::{TaskChange, Verdict};

pub async fn verdict_on(
    connection: &mut SqliteConnection,
    task: TaskId,
    changes: &[TaskChange],
) -> Result<Option<Verdict>, sqlx::Error> {
    let found = query!(
        r#"SELECT moves.id AS "id!", workers.name AS worker, moves.recommendation AS "recommendation!",
               moves.verdict_changes AS "changes!: Json<BTreeMap<ChangeKey, ChangeInVerdict>>",
               moves.causes AS "causes!: Json<Vec<CausesOfChange>>",
               move_attachments.attachment_id AS "reasons!",
               (SELECT feedback_id FROM decisions WHERE verdict_id = moves.id) AS "feedback: i64"
           FROM moves JOIN claims ON claims.id = moves.claim_id
               JOIN workers ON workers.id = claims.worker_id
               JOIN move_attachments ON move_attachments.move_id = moves.id
           WHERE claims.id = (SELECT max(id) FROM claims WHERE task_id = ?1)
               AND claims.lost_as IS NOT 'released' AND moves.recommendation IS NOT NULL
           ORDER BY moves.id DESC LIMIT 1"#,
        task.0
    )
    .fetch_optional(connection)
    .await?;
    let Some(row) = found else {
        return Ok(None);
    };
    let mut said: Vec<_> = row.changes.0.into_iter().collect();
    said.sort_by_key(|(key, _)| {
        let position = changes.iter().position(|change| change.key == key.as_str());
        position.unwrap_or(usize::MAX)
    });
    Ok(Some(Verdict {
        id: VerdictId(row.id),
        feedback: row.feedback.map(AttachmentId),
        worker: row.worker,
        recommendation: row.recommendation.parse().map_err(undecodable)?,
        changes: said,
        causes: row.causes.0,
        reasons: AttachmentId(row.reasons),
    }))
}

pub async fn worker_waiting_for_review(
    connection: &mut SqliteConnection,
    task: TaskId,
) -> Result<Option<i64>, sqlx::Error> {
    query_scalar!(
        "SELECT worker_id FROM claims_waiting_for_review WHERE task_id = ?1",
        task.0
    )
    .fetch_optional(connection)
    .await
}
