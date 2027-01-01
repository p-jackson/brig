use brig_domain::{AttachmentId, AttachmentLabel, FollowUpFilter, TaskId};
use jiff::Timestamp;
use sqlx::sqlite::SqliteConnection;
use sqlx::{query, query_scalar};

use super::Store;
use super::attachments::attachment;
use super::changes::record_change;
use super::projects::project_id;
use crate::{Attachment, Change, ChangeError, Door, FollowUp, ReadError, Unknown};

impl Store {
    pub async fn follow_ups(&self, filter: &FollowUpFilter) -> Result<Vec<FollowUp>, ReadError> {
        let mut transaction = self.reading.begin().await?;
        let project = match &filter.project {
            None => None,
            Some(name) => Some(
                project_id(&mut transaction, name)
                    .await?
                    .ok_or_else(|| Unknown::Project(name.clone()))?,
            ),
        };
        let follow_ups = query!(
            r#"SELECT attachments.id AS "id!", attachments.task_id, workers.name AS worker,
                   follow_up_marks.attachment_id IS NOT NULL AS "is_dealt_with!: bool",
                   follow_up_marks.became_task_id,
                   octet_length(attachments.text) AS "bytes!: u64"
               FROM attachments JOIN claims ON claims.id = attachments.claim_id
                   JOIN workers ON workers.id = claims.worker_id
                   JOIN tasks ON tasks.id = attachments.task_id
                   LEFT JOIN follow_up_marks ON follow_up_marks.attachment_id = attachments.id
               WHERE attachments.label = 'follow-up'
                   AND (?1 IS NULL OR tasks.project_id = ?1)
                   AND (?2 OR follow_up_marks.attachment_id IS NULL)
               ORDER BY attachments.id"#,
            project,
            filter.includes_dealt_with
        )
        .map(|row| FollowUp {
            id: AttachmentId(row.id),
            task: TaskId(row.task_id),
            worker: row.worker,
            is_dealt_with: row.is_dealt_with,
            became: row.became_task_id.map(TaskId),
            bytes: row.bytes,
        })
        .fetch_all(&mut *transaction)
        .await?;
        Ok(follow_ups)
    }

    pub async fn mark_follow_up(
        &self,
        id: AttachmentId,
        is_dealt_with: bool,
        at: Timestamp,
        door: Door,
    ) -> Result<Option<TaskId>, ChangeError> {
        let mut transaction = self.begin_change().await?;
        let follow_up = follow_up(&mut transaction, id).await?;
        if is_marked(&mut transaction, id).await? == is_dealt_with {
            return Ok(None);
        }
        if is_dealt_with {
            mark(&mut transaction, &follow_up, None, at, door).await?;
        } else {
            query!("DELETE FROM follow_up_marks WHERE attachment_id = ?1", id.0)
                .execute(&mut *transaction)
                .await?;
            let change = Change::FollowUpUnmarked {
                follow_up_id: id.0,
                task_id: follow_up.task.0,
            };
            record_change(&mut transaction, at, door, change).await?;
        }
        transaction.commit().await?;
        Ok(Some(follow_up.task))
    }
}

pub async fn follow_up_to_add_from(
    connection: &mut SqliteConnection,
    id: AttachmentId,
) -> Result<Attachment, ChangeError> {
    let follow_up = follow_up(connection, id).await?;
    if is_marked(connection, id).await? {
        return Err(ChangeError::FollowUpDealtWith(id));
    }
    Ok(follow_up)
}

pub async fn mark(
    connection: &mut SqliteConnection,
    follow_up: &Attachment,
    became: Option<TaskId>,
    at: Timestamp,
    door: Door,
) -> Result<(), sqlx::Error> {
    let became_task_id = became.map(|task| task.0);
    query!(
        "INSERT INTO follow_up_marks (attachment_id, became_task_id) VALUES (?1, ?2)",
        follow_up.id.0,
        became_task_id
    )
    .execute(&mut *connection)
    .await?;
    let change = Change::FollowUpMarked {
        follow_up_id: follow_up.id.0,
        task_id: follow_up.task.0,
        became_task_id,
    };
    record_change(connection, at, door, change).await
}

async fn follow_up(
    connection: &mut SqliteConnection,
    id: AttachmentId,
) -> Result<Attachment, ChangeError> {
    let attachment = attachment(connection, id)
        .await?
        .ok_or(Unknown::Attachment(id))?;
    match attachment.label {
        AttachmentLabel::FollowUp => Ok(attachment),
        label => Err(ChangeError::NotAFollowUp { id, label }),
    }
}

async fn is_marked(
    connection: &mut SqliteConnection,
    id: AttachmentId,
) -> Result<bool, sqlx::Error> {
    query_scalar!(
        r#"SELECT EXISTS (SELECT 1 FROM follow_up_marks WHERE attachment_id = ?1)
               AS "exists!: bool""#,
        id.0
    )
    .fetch_one(connection)
    .await
}
