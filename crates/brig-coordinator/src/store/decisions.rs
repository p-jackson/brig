use brig_domain::{
    AttachmentId, AttachmentLabel, CoveredCommits, DecisionKind, NewApproval, NewRejection,
    NewSendBack, TaskId, VerdictId,
};
use jiff::Timestamp;
use sqlx::sqlite::SqliteConnection;
use sqlx::types::Json;
use sqlx::{query, query_scalar};

use super::Store;
use super::attachments::{NewRow, insert};
use super::changes::record_change;
use super::claims::end_claim;
use super::stuck::end_being_stuck;
use super::task_changes::changes_of;
use super::tasks::{end_as_cancelled, summary};
use super::verdicts::verdict_on;
use crate::claims::ClaimEnd;
use crate::decisions::{AnsweredWorker, Approved, SentBack};
use crate::silence::Silence;
use crate::waiting::StuckEnd;
use crate::waiting::Waits;
use crate::{Change, ChangeError, Door};

struct NewDecision {
    kind: DecisionKind,
    commits: Option<CoveredCommits>,
    feedback: Option<AttachmentId>,
    reason: Option<String>,
}

impl Store {
    pub async fn approve(
        &self,
        approval: &NewApproval,
        silence: &Silence<'_>,
        waits: &Waits,
    ) -> Result<AnsweredWorker, ChangeError> {
        let (task, verdict, at) = (approval.task, approval.verdict, silence.now);
        let door = Door::Board;
        let mut transaction = self.begin_change().await?;
        let answered = waiting_on(&mut transaction, silence, waits, task, verdict).await?;
        let changes = changes_of(&mut transaction, task).await?;
        let given = verdict_on(&mut transaction, task, &changes).await?;
        let given = given.ok_or(sqlx::Error::RowNotFound)?;
        let commits = given.commits().map_err(|change| ChangeError::NotBuilt {
            task,
            verdict,
            change: change.clone(),
        })?;
        let decision = NewDecision {
            kind: DecisionKind::Approve,
            commits: Some(commits.clone()),
            feedback: None,
            reason: None,
        };
        keep(&mut transaction, &answered, verdict, &decision, at, door).await?;
        end_being_stuck(&mut transaction, answered.claim, StuckEnd::Approval, at).await?;
        let change = Change::TaskApproved {
            task_id: task.0,
            verdict_id: verdict.0,
            worker: answered.name.clone(),
            commits,
        };
        record_change(&mut transaction, at, door, change).await?;
        transaction.commit().await?;
        Ok(answered)
    }

    pub async fn send_back(
        &self,
        sent: &NewSendBack,
        silence: &Silence<'_>,
        waits: &Waits,
        door: Door,
    ) -> Result<(AnsweredWorker, AttachmentId), ChangeError> {
        let (task, verdict, at) = (sent.task, sent.verdict, silence.now);
        let mut transaction = self.begin_change().await?;
        let answered = waiting_on(&mut transaction, silence, waits, task, verdict).await?;
        let new = NewRow {
            task,
            claim: None,
            label: AttachmentLabel::Feedback,
            change: None,
            text_hash: &sent.feedback_hash(),
            text: &sent.feedback,
        };
        let feedback = AttachmentId(insert(&mut transaction, &new, at).await?);
        let decision = NewDecision {
            kind: DecisionKind::SendBack,
            commits: None,
            feedback: Some(feedback),
            reason: None,
        };
        keep(&mut transaction, &answered, verdict, &decision, at, door).await?;
        end_being_stuck(&mut transaction, answered.claim, StuckEnd::SendBack, at).await?;
        let change = Change::TaskSentBack {
            task_id: task.0,
            verdict_id: verdict.0,
            worker: answered.name.clone(),
            attachment_id: feedback.0,
        };
        record_change(&mut transaction, at, door, change).await?;
        transaction.commit().await?;
        Ok((answered, feedback))
    }

    pub async fn reject(
        &self,
        rejection: &NewRejection,
        silence: &Silence<'_>,
        waits: &Waits,
        door: Door,
    ) -> Result<AnsweredWorker, ChangeError> {
        let (task, verdict, at) = (rejection.task, rejection.verdict, silence.now);
        let mut transaction = self.begin_change().await?;
        let answered = waiting_on(&mut transaction, silence, waits, task, verdict).await?;
        let decision = NewDecision {
            kind: DecisionKind::Reject,
            commits: None,
            feedback: None,
            reason: rejection.reason.clone(),
        };
        keep(&mut transaction, &answered, verdict, &decision, at, door).await?;
        end_claim(&mut transaction, task, Some(ClaimEnd::Rejected), at).await?;
        end_as_cancelled(&mut transaction, task, rejection.reason.as_deref(), at).await?;
        let change = Change::TaskRejected {
            task_id: task.0,
            verdict_id: verdict.0,
            worker: answered.name.clone(),
            reason: decision.reason,
        };
        record_change(&mut transaction, at, door, change).await?;
        transaction.commit().await?;
        Ok(answered)
    }
}

async fn waiting_on(
    connection: &mut SqliteConnection,
    silence: &Silence<'_>,
    waits: &Waits,
    task: TaskId,
    answered: VerdictId,
) -> Result<AnsweredWorker, ChangeError> {
    let state = summary(connection, silence, task).await?.state;
    let waiting = query!(
        "SELECT verdict_id, claim_id, worker_id, workers.name AS worker
         FROM claims_waiting_for_review JOIN workers ON workers.id = worker_id
         WHERE task_id = ?1",
        task.0
    )
    .fetch_optional(connection)
    .await?;
    let waiting = waiting.ok_or(ChangeError::TaskNotWaitingForReview { task, state })?;
    let current = VerdictId(waiting.verdict_id);
    if answered != current {
        return Err(ChangeError::NotTheCurrentVerdict {
            task,
            answered,
            current,
        });
    }
    Ok(AnsweredWorker {
        claim: waiting.claim_id,
        id: waiting.worker_id,
        is_listening: waits.is_held(waiting.worker_id),
        name: waiting.worker,
    })
}

async fn keep(
    connection: &mut SqliteConnection,
    answered: &AnsweredWorker,
    verdict: VerdictId,
    decision: &NewDecision,
    at: Timestamp,
    door: Door,
) -> Result<(), sqlx::Error> {
    let (kind, at) = (decision.kind.as_str(), at.as_millisecond());
    let feedback = decision.feedback.map(|feedback| feedback.0);
    let commits = decision.commits.as_ref().map(Json);
    query!(
        "INSERT INTO decisions (verdict_id, kind, door, made_at_ms, commits, feedback_id, reason,
             was_listening)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
        verdict.0,
        kind,
        door,
        at,
        commits,
        feedback,
        decision.reason,
        answered.is_listening
    )
    .execute(&mut *connection)
    .await?;
    query!(
        "UPDATE workers SET quiet_periods = quiet_periods + 1 WHERE id = ?1",
        answered.id
    )
    .execute(connection)
    .await?;
    Ok(())
}

pub async fn approved(
    connection: &mut SqliteConnection,
    claim: i64,
) -> Result<Option<Approved>, sqlx::Error> {
    let Some(commits) = approved_commits(connection, claim).await? else {
        return Ok(None);
    };
    let unread = query_scalar!(
        r#"SELECT attachments.id AS "id!"
           FROM attachments JOIN claims ON claims.task_id = attachments.task_id
           WHERE claims.id = ?1 AND attachments.claim_id IS NULL
               AND attachments.id NOT IN
                   (SELECT attachment_id FROM attachment_reads
                    WHERE attachment_reads.claim_id = claims.id)
           ORDER BY attachments.id"#,
        claim
    )
    .fetch_all(connection)
    .await?;
    let unread = unread.into_iter().map(AttachmentId).collect();
    Ok(Some(Approved { commits, unread }))
}

pub async fn approved_commits(
    connection: &mut SqliteConnection,
    claim: i64,
) -> Result<Option<CoveredCommits>, sqlx::Error> {
    let commits = query_scalar!(
        r#"SELECT commits AS "commits!: Json<CoveredCommits>" FROM claims_approved
           WHERE claim_id = ?1"#,
        claim
    )
    .fetch_optional(connection)
    .await?;
    Ok(commits.map(|Json(commits)| commits))
}

pub async fn was_approval_dropped(
    connection: &mut SqliteConnection,
    claim: i64,
) -> Result<bool, sqlx::Error> {
    query_scalar!(
        r#"SELECT EXISTS (SELECT 1 FROM dropped_approvals WHERE claim_id = ?1) AS "was!: bool""#,
        claim
    )
    .fetch_one(connection)
    .await
}

pub async fn sent_back(
    connection: &mut SqliteConnection,
    claim: i64,
) -> Result<Option<SentBack>, sqlx::Error> {
    query!(
        r#"SELECT feedback_id AS "feedback!", is_standing AS "is_standing!: bool"
           FROM claims_sent_back WHERE claim_id = ?1"#,
        claim
    )
    .map(|row| SentBack {
        feedback: AttachmentId(row.feedback),
        is_taken_up: !row.is_standing,
    })
    .fetch_optional(connection)
    .await
}
