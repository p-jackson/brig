use std::collections::{BTreeMap, BTreeSet};

use brig_domain::{
    AttachmentId, AttachmentLabel, ChangeKey, ChecksResult, Examination, NewAttachment,
    NewGuidance, ReviewResult, TaskId, TaskState,
};
use brig_proto::worker::{Refusal, RefusalReason};
use jiff::Timestamp;
use sqlx::sqlite::SqliteConnection;
use sqlx::{query, query_scalar};

use super::Store;
use super::changes::record_change;
use super::claims::{Held, holding};
use super::moves::undecodable;
use super::task_changes::has_change;
use super::tasks::{is_in_project, summary};
use crate::attachments::{HandedIn, HandedInResult};
use crate::claims::WorkerCallError;
use crate::silence::Silence;
use crate::{Attachment, Change, ChangeError, Door, ReadError, Unknown};

const CHARACTERS_OF_AN_OPENING: i64 = 1_024;

impl Store {
    pub async fn attachment(&self, id: AttachmentId) -> Result<(Attachment, String), ReadError> {
        let mut transaction = self.reading.begin().await?;
        let attachment = attachment(&mut transaction, id)
            .await?
            .ok_or(Unknown::Attachment(id))?;
        let text = text(&mut transaction, id).await?;
        Ok((attachment, text))
    }

    pub async fn openings_of_attachments(
        &self,
        task: TaskId,
        after: Option<AttachmentId>,
    ) -> Result<BTreeMap<AttachmentId, String>, ReadError> {
        let after = after.map(|id| id.0);
        let openings = query!(
            r#"SELECT id AS "id!", substr(text, 1, ?1) AS "opening!: String" FROM attachments
               WHERE task_id = ?2 AND (?3 IS NULL OR id > ?3)"#,
            CHARACTERS_OF_AN_OPENING,
            task.0,
            after
        )
        .map(|row| (AttachmentId(row.id), row.opening))
        .fetch_all(&self.reading)
        .await?;
        Ok(openings.into_iter().collect())
    }

    pub async fn moves_of_attachments(
        &self,
        task: TaskId,
    ) -> Result<BTreeMap<AttachmentId, HandedIn>, ReadError> {
        let rows = query!(
            r#"SELECT move_attachments.attachment_id AS "attachment!", moves.change_key,
                   moves.round AS "round: u32", moves.checks_result,
                   moves.claim_id IS
                       (SELECT id FROM claims
                        WHERE id = (SELECT max(id) FROM claims WHERE task_id = ?1)
                            AND lost_as IS NOT 'released') AS "is_under_latest_claim!: bool",
                   reviews.reviewer AS "reviewer?", reviews.result AS "review?"
               FROM claims JOIN moves ON moves.claim_id = claims.id
                   JOIN move_attachments ON move_attachments.move_id = moves.id
                   LEFT JOIN reviews ON reviews.move_id = moves.id
                       AND reviews.attachment_id = move_attachments.attachment_id
               WHERE claims.task_id = ?1 ORDER BY moves.id"#,
            task.0
        )
        .fetch_all(&self.reading)
        .await?;
        let mut moves: BTreeMap<AttachmentId, HandedIn> = BTreeMap::new();
        let mut latest = BTreeMap::new();
        for row in rows {
            let attachment = AttachmentId(row.attachment);
            let mut outcome = None;
            if let Some(result) = row.checks_result {
                let result: ChecksResult = result.parse().map_err(undecodable)?;
                outcome = Some((Examination::Checks, result.into()));
            }
            if let Some((reviewer, result)) = row.reviewer.zip(row.review) {
                let result: ReviewResult = result.parse().map_err(undecodable)?;
                let reviewer = reviewer.parse().map_err(undecodable)?;
                outcome = Some((Examination::Review(reviewer), result.into()));
            }
            let is_under_latest_claim = row.is_under_latest_claim;
            let handed_in = moves.entry(attachment).or_insert_with(|| HandedIn {
                change: row.change_key.clone(),
                is_under_latest_claim,
                result: None,
            });
            if let Some(((examination, outcome), round)) = outcome.zip(row.round) {
                let result = handed_in.result.get_or_insert_with(|| HandedInResult {
                    round,
                    outcomes: BTreeMap::new(),
                    latest: BTreeSet::new(),
                });
                result.outcomes.insert(examination, outcome);
                if is_under_latest_claim {
                    latest.insert((row.change_key, examination), attachment);
                }
            }
        }
        for ((_, examination), attachment) in latest {
            let handed_in = moves.get_mut(&attachment);
            if let Some(result) = handed_in.and_then(|handed_in| handed_in.result.as_mut()) {
                result.latest.insert(examination);
            }
        }
        Ok(moves)
    }

    pub async fn attachment_for_worker(
        &self,
        worker: i64,
        id: AttachmentId,
        at: Timestamp,
    ) -> Result<(Attachment, String), WorkerCallError> {
        let mut call = self.begin_call(worker, at).await?;
        let held = call.held.as_ref().ok_or(RefusalReason::NoTaskHeld)?;
        let attachment = readable_attachment(&mut call.transaction, held, id).await?;
        let text = text(&mut call.transaction, id).await?;
        if attachment.worker.is_none() && attachment.task == held.task {
            query!(
                "INSERT INTO attachment_reads (claim_id, attachment_id) VALUES (?1, ?2)
                 ON CONFLICT DO NOTHING",
                held.claim,
                id.0
            )
            .execute(&mut *call.transaction)
            .await?;
        }
        call.transaction.commit().await?;
        Ok((attachment, text))
    }

    pub async fn add_attachment(
        &self,
        worker: i64,
        attachment: &NewAttachment,
        most: u32,
        at: Timestamp,
    ) -> Result<(AttachmentId, bool), WorkerCallError> {
        let mut call = self.begin_call_about(attachment.task, worker, at).await?;
        let claim = holding(call.held.as_ref(), attachment.task)?.claim;
        let label = attachment.label.as_str();
        let change = attachment.change.as_ref();
        let key = change.map(ChangeKey::as_str);
        let text_hash = &attachment.text_hash()[..];
        let added_before = query_scalar!(
            r#"SELECT id AS "id!" FROM attachments
               WHERE claim_id = ?1 AND label = ?2 AND text_hash = ?3
                   AND change_key IS ?4
                   AND NOT EXISTS (SELECT 1 FROM move_attachments
                                   WHERE attachment_id = attachments.id)"#,
            claim,
            label,
            text_hash,
            key
        )
        .fetch_optional(&mut *call.transaction)
        .await?;
        let id = if let Some(id) = added_before {
            id
        } else {
            if let Some(change) = change
                && !has_change(&mut call.transaction, claim, change).await?
            {
                let refusal = Refusal::from(RefusalReason::NoSuchChange).naming("change");
                return Err(WorkerCallError::from(refusal).about(attachment.task));
            }
            let count = query_scalar!(
                "SELECT count(*) FROM attachments WHERE claim_id = ?1",
                claim
            )
            .fetch_one(&mut *call.transaction)
            .await?;
            if count >= i64::from(most) {
                let refused = WorkerCallError::from(RefusalReason::TooManyAttachments);
                return Err(refused.about(attachment.task));
            }
            let new = NewRow {
                task: attachment.task,
                claim: Some(claim),
                label: attachment.label,
                change: key,
                text_hash,
                text: &attachment.text,
            };
            insert(&mut call.transaction, &new, at).await?
        };
        call.transaction.commit().await?;
        Ok((AttachmentId(id), added_before.is_none()))
    }

    pub async fn add_guidance(
        &self,
        guidance: &NewGuidance,
        silence: &Silence<'_>,
        door: Door,
    ) -> Result<AttachmentId, ChangeError> {
        let (task, at) = (guidance.task, silence.now);
        let mut transaction = self.begin_change().await?;
        let state = summary(&mut transaction, silence, task).await?.state;
        if let TaskState::Complete | TaskState::Cancelled = state {
            return Err(ChangeError::TaskEnded { task, state });
        }
        let new = NewRow {
            task,
            claim: None,
            label: AttachmentLabel::Guidance,
            change: None,
            text_hash: &guidance.text_hash(),
            text: &guidance.text,
        };
        let id = insert(&mut transaction, &new, at).await?;
        let change = Change::GuidanceAdded {
            task_id: task.0,
            attachment_id: id,
        };
        record_change(&mut transaction, at, door, change).await?;
        transaction.commit().await?;
        Ok(AttachmentId(id))
    }
}

pub struct NewRow<'a> {
    pub task: TaskId,
    pub claim: Option<i64>,
    pub label: AttachmentLabel,
    pub change: Option<&'a str>,
    pub text_hash: &'a [u8],
    pub text: &'a str,
}

pub async fn insert(
    connection: &mut SqliteConnection,
    new: &NewRow<'_>,
    at: Timestamp,
) -> Result<i64, sqlx::Error> {
    let label = new.label.as_str();
    let at = at.as_millisecond();
    let inserted = query!(
        "INSERT INTO attachments (task_id, claim_id, label, text_hash, added_at_ms, text, change_key)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        new.task.0,
        new.claim,
        label,
        new.text_hash,
        at,
        new.text,
        new.change
    )
    .execute(connection)
    .await?;
    Ok(inserted.last_insert_rowid())
}

pub async fn readable_attachment(
    connection: &mut SqliteConnection,
    held: &Held,
    id: AttachmentId,
) -> Result<Attachment, WorkerCallError> {
    let attachment = attachment(connection, id)
        .await?
        .ok_or(RefusalReason::NotAllowed)?;
    let may_read = if attachment.worker.is_none() {
        is_in_project(connection, attachment.task, held.project).await?
    } else {
        may_read_workers_text(connection, held.task, attachment.task).await?
    };
    if may_read {
        Ok(attachment)
    } else {
        Err(RefusalReason::NotAllowed.into())
    }
}

pub async fn may_read_workers_text(
    connection: &mut SqliteConnection,
    held: TaskId,
    of: TaskId,
) -> Result<bool, sqlx::Error> {
    query_scalar!(
        r#"SELECT ?1 = ?2 OR EXISTS (SELECT 1 FROM task_dependencies
                                     WHERE task_id = ?1 AND dependency_id = ?2)
               AS "may_read!: bool""#,
        held.0,
        of.0
    )
    .fetch_one(connection)
    .await
}

pub async fn of_task_and_reports_of_its_dependencies(
    connection: &mut SqliteConnection,
    task: TaskId,
) -> Result<Vec<Attachment>, sqlx::Error> {
    query!(
        r#"SELECT attachments.id AS "id!", attachments.task_id, attachments.label,
               workers.name AS "worker?", attachments.change_key
           FROM attachments LEFT JOIN claims ON claims.id = attachments.claim_id
               LEFT JOIN workers ON workers.id = claims.worker_id
           WHERE attachments.task_id = ?1
               OR (attachments.task_id IN
                       (SELECT dependency_id FROM task_dependencies WHERE task_id = ?1)
                   AND EXISTS (SELECT 1 FROM move_attachments
                               JOIN moves ON moves.id = move_attachments.move_id
                               WHERE move_attachments.attachment_id = attachments.id
                                   AND moves.kind = 'report'))
           ORDER BY attachments.id"#,
        task.0
    )
    .try_map(|row| found(row.id, row.task_id, &row.label, row.worker, row.change_key))
    .fetch_all(connection)
    .await
}

pub async fn attachment(
    connection: &mut SqliteConnection,
    id: AttachmentId,
) -> Result<Option<Attachment>, sqlx::Error> {
    query!(
        r#"SELECT attachments.id AS "id!", attachments.task_id, attachments.label,
               workers.name AS "worker?", attachments.change_key
           FROM attachments LEFT JOIN claims ON claims.id = attachments.claim_id
               LEFT JOIN workers ON workers.id = claims.worker_id
           WHERE attachments.id = ?1"#,
        id.0
    )
    .try_map(|row| found(row.id, row.task_id, &row.label, row.worker, row.change_key))
    .fetch_optional(connection)
    .await
}

async fn text(connection: &mut SqliteConnection, id: AttachmentId) -> Result<String, sqlx::Error> {
    query_scalar!("SELECT text FROM attachments WHERE id = ?1", id.0)
        .fetch_one(connection)
        .await
}

fn found(
    id: i64,
    task: i64,
    label: &str,
    worker: Option<String>,
    change: Option<String>,
) -> Result<Attachment, sqlx::Error> {
    Ok(Attachment {
        id: AttachmentId(id),
        task: TaskId(task),
        label: label
            .parse()
            .map_err(|error| sqlx::Error::Decode(Box::new(error)))?,
        worker,
        change,
    })
}
