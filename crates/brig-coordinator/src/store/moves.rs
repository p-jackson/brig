use std::collections::BTreeMap;
use std::error::Error;

use brig_domain::{
    AttachmentId, BranchName, BuiltChange, CausesOfChange, ChangeInVerdict, ChangeKey,
    ChangeProgress, CheckedChange, ClaimMarks, CommitId, CoveredCommits, DecisionKind,
    DroppedChange, GivenReview, GivenVerdict, LastVerdict, Move, MoveValues, NewMove,
    PlannedChange, Progress, PullRequest, ReportedWork, ReviewedChange, Reviewer, TaskId, TaskKind,
    VerdictId, revised_by,
};
use brig_proto::worker::{self, Refusal, RefusalReason};
use jiff::Timestamp;
use sqlx::sqlite::SqliteConnection;
use sqlx::types::Json;
use sqlx::{query, query_scalar};

use super::Store;
use super::attachments::readable_attachment;
use super::bases::{CheckedBase, record_checked_base};
use super::claims::{Held, end_claim, holding};
use super::decisions::{approved, approved_commits, sent_back, was_approval_dropped};
use super::implementing::{base_of, below_is_not_implemented};
use super::progress::{answer_in, changes_of_claim, dropped_of_claim, progress_of};
use super::pull_requests::{self, opened_by, repository_on_github};
use super::reports::keep_commit;
use super::stuck::end_being_stuck;
use super::task_changes::revise_changes;
use crate::Attachment;
use crate::claims::WorkerCallError;
use crate::git::GitError;
use crate::implementing::{not_fetched, refused};
use crate::moves::Accepted;
use crate::waiting::StuckEnd;

impl Store {
    pub async fn make_move(
        &self,
        worker: i64,
        made: &NewMove,
        at: Timestamp,
        checked: Option<&CheckedBase>,
    ) -> Result<Accepted, WorkerCallError> {
        let keep = async { Ok(()) };
        self.make_move_and(worker, made, at, checked, keep).await
    }

    pub async fn make_move_and(
        &self,
        worker: i64,
        made: &NewMove,
        at: Timestamp,
        checked: Option<&CheckedBase>,
        keep: impl Future<Output = Result<(), GitError>>,
    ) -> Result<Accepted, WorkerCallError> {
        let mut call = self.begin_call_about(made.task, worker, at).await?;
        let last = last_move(&mut call.transaction, worker, made.task).await?;
        let mut is_repeated = last.as_ref().is_some_and(|last| last.is_repeated_by(made));
        let held = match holding(call.held.as_ref(), made.task) {
            Err(_) if is_repeated => {
                call.transaction.commit().await?;
                return Ok(Accepted::default());
            }
            held => held?,
        };
        if let MoveValues::SelfReview(reviewed) = &made.values {
            let changes = changes_of_claim(&mut call.transaction, held.claim).await?;
            is_repeated = is_repeated
                && about(&changes, made).is_some_and(|change| change.still_counts(reviewed));
        }
        if let Some(checked) = checked.filter(|checked| checked.claim == held.claim) {
            let (base, was_found) = (&checked.base, checked.was_found);
            record_checked_base(&mut call.transaction, held.claim, base, was_found).await?;
        }
        let mut accepted_next = Vec::new();
        if !is_repeated {
            let allowed = check(&mut call.transaction, held, last.as_ref(), made).await?;
            let about = allowed.change.as_ref();
            let causes = &allowed.causes;
            let id = insert(&mut call.transaction, made, held.claim, about, causes, at).await?;
            if made.kind() == Move::Plan {
                revise_changes(&mut call.transaction, held.claim, id, &allowed.planned).await?;
            }
            if made.commit_to_keep().is_some() {
                keep_commit(&mut call.transaction, id, at).await?;
            }
            end_being_stuck(&mut call.transaction, held.claim, StuckEnd::Worker, at).await?;
            accepted_next = allowed.accepted_next;
        }
        let answer = last.filter(|_| is_repeated).and_then(|last| last.answer);
        let accepted = accepted(&mut call.transaction, held, made, answer).await?;
        if accepted.progress.is_none() {
            complete(&mut call.transaction, made.task, at).await?;
        }
        if !is_repeated {
            keep.await.map_err(|error| {
                let reason = not_fetched(made.task, &error);
                refused(made.task, reason, &accepted_next)
            })?;
        }
        call.transaction.commit().await?;
        Ok(accepted)
    }
}

pub struct LastMove {
    id: i64,
    pub made: NewMove,
    answer: Option<DecisionKind>,
}

impl LastMove {
    pub fn is_repeated_by(&self, made: &NewMove) -> bool {
        !self.is_sent_back() && made.repeats(&self.made)
    }

    pub fn verdict(&self) -> Option<&GivenVerdict> {
        self.made.verdict().filter(|_| !self.is_sent_back())
    }

    pub fn standing_verdict(&self) -> Option<VerdictId> {
        self.verdict().map(|_| VerdictId(self.id))
    }

    fn is_sent_back(&self) -> bool {
        self.answer == Some(DecisionKind::SendBack)
    }

    fn as_verdict(&self) -> Option<LastVerdict> {
        self.made
            .recommendation()
            .map(|recommendation| LastVerdict {
                recommendation,
                answer: self.answer,
            })
    }
}

async fn accepted(
    connection: &mut SqliteConnection,
    held: &Held,
    made: &NewMove,
    answer: Option<DecisionKind>,
) -> Result<Accepted, sqlx::Error> {
    let changes = changes_of_claim(connection, held.claim).await?;
    Ok(Accepted {
        progress: Progress::of(
            held.kind,
            Some(made.kind()),
            made.recommendation().map(|recommendation| LastVerdict {
                recommendation,
                answer,
            }),
            &changes,
        ),
        round: about(&changes, made).and_then(ChangeProgress::round),
        approved: approved(connection, held.claim).await?,
    })
}

fn about<'a>(changes: &'a [ChangeProgress], made: &NewMove) -> Option<&'a ChangeProgress> {
    let key = made.change()?;
    changes.iter().find(|change| change.key == *key)
}

pub struct Allowed {
    pub base: Option<CommitId>,
    pub is_lowest: bool,
    pub accepted_next: Vec<worker::Move>,
    change: Option<ChangeProgress>,
    causes: Vec<CausesOfChange>,
    planned: Vec<PlannedChange>,
}

#[derive(Default)]
struct Grounds {
    base: Option<CommitId>,
    causes: Vec<CausesOfChange>,
    planned: Vec<PlannedChange>,
}

pub async fn check(
    connection: &mut SqliteConnection,
    held: &Held,
    last: Option<&LastMove>,
    made: &NewMove,
) -> Result<Allowed, WorkerCallError> {
    let refused_about_the_task = |error: WorkerCallError| error.about(held.task);
    let mut attachments = Vec::new();
    for id in made.attachments() {
        let attachment = readable_attachment(connection, held, id).await;
        attachments.push(attachment.map_err(refused_about_the_task)?);
    }
    if !held.is_start_confirmed {
        let refused = RefusalReason::StartNotConfirmed.into();
        return Err(refused_about_the_task(refused));
    }
    let changes = changes_of_claim(connection, held.claim).await?;
    let dropped = dropped_of_claim(connection, held.claim).await?;
    let sent_back = sent_back(connection, held.claim).await?;
    let verdict = last.and_then(LastMove::verdict);
    let progress = Progress::of(
        held.kind,
        last.map(|last| last.made.kind()),
        last.and_then(LastMove::as_verdict),
        &changes,
    );
    if verdict.is_some() && made.kind() != Move::Opened {
        let accepted_next = progress.as_ref().map(|it| &it.accepted_next[..]);
        let accepted_next = accepted_next.unwrap_or_default();
        if !accepted_next.contains(&made.kind()) {
            let accepted_next: Vec<_> = accepted_next.iter().copied().map(Into::into).collect();
            let reason = RefusalReason::VerdictAccepted;
            return Err(refused(held.task, reason, &accepted_next));
        }
    }
    let change = about(&changes, made);
    let is_sent_back = progress.as_ref().is_some_and(|it| it.is_sent_back);
    let accepted_next = match (change, progress) {
        (Some(_), Some(progress)) if progress.is_sent_back || verdict.is_some() => {
            progress.accepted_next
        }
        (Some(change), _) => change.accepted_next().to_vec(),
        (None, Some(progress)) => progress.accepted_next,
        (None, None) => Vec::new(),
    };
    let refusing = |refusal: Refusal| {
        let accepted_next = accepted_next.iter().copied().map(worker::Move::from);
        refused_about_the_task(refusal.accepting(accepted_next).into())
    };
    let feedback = sent_back.as_ref().map(|sent_back| sent_back.feedback);
    if let Some(feedback) =
        feedback.filter(|_| is_sent_back && !accepted_next.contains(&made.kind()))
    {
        return Err(refusing(after_a_send_back(feedback)));
    }
    let is_in_order = match &made.values {
        MoveValues::Implement(_)
        | MoveValues::Checks(_)
        | MoveValues::SelfReview(_)
        | MoveValues::Verdict(_) => !changes.is_empty(),
        MoveValues::Plan(_) | MoveValues::Report(_) | MoveValues::Opened(_) => {
            accepted_next.contains(&made.kind())
        }
    };
    if let Some(below) = change.and_then(|change| not_implemented_below(&changes, change)) {
        return Err(refusing(below_is_not_implemented(below)));
    }
    let out_of_order = (!is_in_order).then_some(RefusalReason::MoveOutOfOrder);
    let refused = match out_of_order {
        Some(reason) => Some(reason),
        None => may_not_rest_on(connection, held, made, &attachments).await?,
    };
    let grounds = match (refused, &made.values, verdict) {
        (Some(reason), _, _) => Err(Refusal::from(reason).into()),
        (None, MoveValues::Opened(opened), Some(verdict)) => {
            let allowed = may_open(connection, held, verdict, opened).await;
            let allowed = allowed.map_err(|error| refused_about_the_task(error.into()))?;
            allowed.map(|()| Grounds::default())
        }
        (None, _, _) => {
            let marks = ClaimMarks {
                was_sent_back: sent_back.is_some(),
                was_approval_dropped: was_approval_dropped(connection, held.claim).await?,
            };
            for_its_values(held, &changes, &dropped, marks, made)
        }
    };
    let Grounds {
        base,
        causes,
        planned,
    } = grounds.map_err(|refusal| refusing(*refusal))?;
    let is_lowest = changes.first().map(|lowest| &lowest.key) == made.change();
    let change = change.cloned();
    let accepted_next = accepted_next.iter().copied().map(worker::Move::from);
    Ok(Allowed {
        base,
        is_lowest,
        accepted_next: accepted_next.collect(),
        change,
        causes,
        planned,
    })
}

async fn may_not_rest_on(
    connection: &mut SqliteConnection,
    held: &Held,
    made: &NewMove,
    attachments: &[Attachment],
) -> Result<Option<RefusalReason>, sqlx::Error> {
    for attachment in attachments {
        if !is_of_claim(connection, attachment.id, held.claim).await? {
            return Ok(Some(RefusalReason::AttachmentOfAnotherClaim));
        }
        if Some(attachment.label) != made.kind().rests_on() {
            return Ok(Some(RefusalReason::AttachmentLabel));
        }
        if is_used(connection, attachment.id).await? {
            return Ok(Some(RefusalReason::AttachmentUsed));
        }
    }
    Ok(None)
}

async fn may_open(
    connection: &mut SqliteConnection,
    held: &Held,
    verdict: &GivenVerdict,
    opened: &BTreeMap<ChangeKey, PullRequest>,
) -> Result<Result<(), Box<Refusal>>, sqlx::Error> {
    let repository = repository_on_github(connection, held.task).await?;
    let covered = match approved_commits(connection, held.claim).await? {
        Some(approved) => Ok(approved),
        None => CoveredCommits::of(&verdict.changes),
    };
    Ok(covered.map_or_else(
        |not_built| {
            let refusal = Refusal::from(RefusalReason::ChangeNotImplemented);
            Err(refusal.of_change(not_built.as_str()).into())
        },
        |covered| covered.allows(opened, &repository),
    ))
}

pub fn after_a_send_back(feedback: AttachmentId) -> Refusal {
    Refusal::from(RefusalReason::SentBack).with_feedback(feedback.0)
}

fn not_implemented_below<'a>(
    changes: &'a [ChangeProgress],
    change: &ChangeProgress,
) -> Option<&'a ChangeProgress> {
    let mut below = changes.iter().take_while(|below| below.key != change.key);
    below.find(|below| below.commits.is_none())
}

fn for_its_values(
    held: &Held,
    changes: &[ChangeProgress],
    dropped: &[DroppedChange],
    marks: ClaimMarks,
    made: &NewMove,
) -> Result<Grounds, Box<Refusal>> {
    let mut grounds = Grounds::default();
    let change = || {
        let no_such_change = Refusal::from(RefusalReason::NoSuchChange);
        let change = about(changes, made);
        change.ok_or_else(|| Box::new(no_such_change.naming("change")))
    };
    match &made.values {
        MoveValues::Plan(planned) => {
            for_its_changes(held, made)?;
            grounds.planned = revised_by(planned, changes, dropped)?;
        }
        MoveValues::Report(_) => for_its_changes(held, made)?,
        MoveValues::Implement(built) => grounds.base = Some(base_of(changes, built)?),
        MoveValues::Checks(checked) => change()?.takes_commit(&checked.commit)?,
        MoveValues::SelfReview(reviewed) => {
            let reviews = &reviewed.reviews;
            change()?.takes_reviews_of(|reviewer| reviews.contains_key(&reviewer))?;
        }
        MoveValues::Verdict(verdict) => {
            grounds.causes = verdict.judged_on(changes, dropped, marks)?;
        }
        MoveValues::Opened(_) => return Err(Refusal::from(RefusalReason::MoveOutOfOrder).into()),
    }
    Ok(grounds)
}

pub async fn accepted_next(
    connection: &mut SqliteConnection,
    held: &Held,
) -> Result<Vec<Move>, sqlx::Error> {
    let progress = progress_of(connection, held.claim, held.kind).await?;
    Ok(progress.map_or_else(Vec::new, |progress| progress.accepted_next))
}

fn for_its_changes(held: &Held, made: &NewMove) -> Result<(), Box<Refusal>> {
    if made.task_kind() != held.kind {
        let reason = match held.kind {
            TaskKind::PullRequest => RefusalReason::NoChanges,
            TaskKind::Report => RefusalReason::ChangesNotTaken,
        };
        return Err(Refusal::from(reason).naming("changes").into());
    }
    let mut changes = made.changes().iter();
    let below = held
        .minimum_risk
        .and_then(|minimum| changes.find(|change| change.values.risk_level < minimum));
    below.map_or(Ok(()), |below| {
        let refusal = Refusal::from(RefusalReason::RiskBelowMinimum);
        Err(refusal.of_change(below.key.as_str()).into())
    })
}

pub async fn last_move(
    connection: &mut SqliteConnection,
    worker: i64,
    task: TaskId,
) -> Result<Option<LastMove>, sqlx::Error> {
    let row = query!(
        r#"SELECT id, kind, change_key, base, head, branch, checks_result, recommendation,
               verdict_changes AS "verdict_changes: Json<BTreeMap<ChangeKey, ChangeInVerdict>>",
               planned_changes AS "planned_changes: Json<Vec<PlannedChange>>",
               (SELECT attachment_id FROM move_attachments WHERE move_id = moves.id)
                   AS "attachment: i64",
               (SELECT decisions.kind FROM decisions WHERE verdict_id = moves.id) AS answer
           FROM moves
           WHERE claim_id = (SELECT max(id) FROM claims WHERE worker_id = ?1 AND task_id = ?2)
               AND (SELECT lost_as FROM claims WHERE id = claim_id) IS NULL
           ORDER BY id DESC LIMIT 1"#,
        worker,
        task.0
    )
    .fetch_optional(&mut *connection)
    .await?;
    let Some(row) = row else {
        return Ok(None);
    };
    let kind = row.kind.parse().map_err(undecodable)?;
    let change = || {
        let key = row.change_key.unwrap_or_default();
        key.try_into().map_err(undecodable)
    };
    let head = || {
        let head = row.head.clone().unwrap_or_default();
        head.parse().map_err(undecodable)
    };
    let mut attachment = row.attachment.map(AttachmentId);
    let values = match kind {
        Move::Plan => {
            let changes = row.planned_changes.map(|Json(changes)| changes);
            MoveValues::Plan(changes.unwrap_or_default())
        }
        Move::Report => MoveValues::Report(ReportedWork {
            commit: row
                .head
                .map(|commit| commit.parse().map_err(undecodable))
                .transpose()?,
            branch: row
                .branch
                .map(|branch| branch.parse().map_err(undecodable))
                .transpose()?,
        }),
        Move::Implement => MoveValues::Implement(BuiltChange {
            change: change()?,
            base: row
                .base
                .map(|base| base.parse().map_err(undecodable))
                .transpose()?,
            head: head()?,
        }),
        Move::Checks => MoveValues::Checks(CheckedChange {
            change: change()?,
            commit: head()?,
            result: row
                .checks_result
                .unwrap_or_default()
                .parse()
                .map_err(undecodable)?,
        }),
        Move::SelfReview => {
            attachment = None;
            MoveValues::SelfReview(ReviewedChange {
                change: change()?,
                reviews: reviews_of(connection, row.id).await?,
            })
        }
        Move::Verdict => {
            let recommendation = row.recommendation.unwrap_or_default();
            let changes = row.verdict_changes.map(|Json(changes)| changes);
            MoveValues::Verdict(GivenVerdict {
                recommendation: recommendation.parse().map_err(undecodable)?,
                changes: changes.unwrap_or_default(),
            })
        }
        Move::Opened => MoveValues::Opened(opened_by(connection, row.id).await?),
    };
    Ok(Some(LastMove {
        id: row.id,
        made: NewMove {
            task,
            values,
            attachment,
        },
        answer: answer_in(row.answer.as_deref())?,
    }))
}

async fn reviews_of(
    connection: &mut SqliteConnection,
    id: i64,
) -> Result<BTreeMap<Reviewer, GivenReview>, sqlx::Error> {
    query!(
        "SELECT reviewer, result, attachment_id FROM reviews WHERE move_id = ?1",
        id
    )
    .try_map(|row| {
        let review = GivenReview {
            result: row.result.parse().map_err(undecodable)?,
            attachment: AttachmentId(row.attachment_id),
        };
        Ok((row.reviewer.parse().map_err(undecodable)?, review))
    })
    .fetch_all(connection)
    .await
    .map(|reviews| reviews.into_iter().collect())
}

pub fn undecodable(error: impl Error + Send + Sync + 'static) -> sqlx::Error {
    sqlx::Error::Decode(Box::new(error))
}

async fn is_of_claim(
    connection: &mut SqliteConnection,
    attachment: AttachmentId,
    claim: i64,
) -> Result<bool, sqlx::Error> {
    query_scalar!(
        r#"SELECT EXISTS (SELECT 1 FROM attachments WHERE id = ?1 AND claim_id = ?2)
               AS "exists!: bool""#,
        attachment.0,
        claim
    )
    .fetch_one(connection)
    .await
}

async fn is_used(
    connection: &mut SqliteConnection,
    attachment: AttachmentId,
) -> Result<bool, sqlx::Error> {
    query_scalar!(
        r#"SELECT EXISTS (SELECT 1 FROM move_attachments WHERE attachment_id = ?1)
               AS "exists!: bool""#,
        attachment.0
    )
    .fetch_one(connection)
    .await
}

pub async fn insert(
    connection: &mut SqliteConnection,
    made: &NewMove,
    claim: i64,
    about: Option<&ChangeProgress>,
    causes: &[CausesOfChange],
    at: Timestamp,
) -> Result<i64, sqlx::Error> {
    let (mut base, mut head, mut result) = (None, None, None);
    let (mut fingerprint, mut values) = (None, None);
    let (mut round, mut verdict, mut branch) = (None, None, None);
    let last_round = about.and_then(ChangeProgress::round);
    match &made.values {
        MoveValues::Plan(_) | MoveValues::Opened(_) => {}
        MoveValues::Report(work) => {
            head = work.commit.as_ref().map(CommitId::as_str);
            branch = work.branch.as_ref().map(BranchName::as_str);
        }
        MoveValues::Implement(built) => {
            base = built.base.as_ref().map(CommitId::as_str);
            head = Some(built.head.as_str());
        }
        MoveValues::Checks(checked) => {
            head = Some(checked.commit.as_str());
            result = Some(checked.result.as_str());
            round = Some(last_round.unwrap_or(0) + 1);
        }
        MoveValues::SelfReview(_) => {
            let commits = about.and_then(|change| change.commits.as_ref());
            fingerprint = commits.map(|commits| commits.fingerprint.as_str());
            values = about.map(|change| Json(change.values.without_judgement_calls()));
            round = about.and_then(|change| change.checks.as_ref().map(|checks| checks.round));
        }
        MoveValues::Verdict(given) => verdict = Some(given),
    }
    let recommendation = verdict.map(|verdict| verdict.recommendation.as_str());
    let verdict_changes = verdict.map(|verdict| Json(&verdict.changes));
    let causes = verdict.map(|_| Json(causes));
    let change = made.change().map(ChangeKey::as_str);
    let kind = made.kind().as_str();
    let changes = made.changes();
    let changes = (!changes.is_empty()).then_some(Json(changes));
    let at = at.as_millisecond();
    let id = query!(
        "INSERT INTO moves
             (claim_id, kind, accepted_at_ms, planned_changes, change_key, base, head,
              checks_result, round, reviewed_fingerprint, reviewed_values, recommendation,
              verdict_changes, causes, branch)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15)",
        claim,
        kind,
        at,
        changes,
        change,
        base,
        head,
        result,
        round,
        fingerprint,
        values,
        recommendation,
        verdict_changes,
        causes,
        branch
    )
    .execute(&mut *connection)
    .await?
    .last_insert_rowid();
    for attachment in made.attachments() {
        query!(
            "INSERT INTO move_attachments (attachment_id, move_id) VALUES (?1, ?2)",
            attachment.0,
            id
        )
        .execute(&mut *connection)
        .await?;
    }
    if let MoveValues::Opened(opened) = &made.values {
        pull_requests::insert(connection, id, opened).await?;
    }
    if let MoveValues::SelfReview(reviewed) = &made.values {
        for (reviewer, review) in &reviewed.reviews {
            let (reviewer, result) = (reviewer.as_str(), review.result.as_str());
            query!(
                "INSERT INTO reviews (move_id, reviewer, result, attachment_id)
                 VALUES (?1, ?2, ?3, ?4)",
                id,
                reviewer,
                result,
                review.attachment.0
            )
            .execute(&mut *connection)
            .await?;
        }
    }
    Ok(id)
}

async fn complete(
    connection: &mut SqliteConnection,
    task: TaskId,
    at: Timestamp,
) -> Result<(), sqlx::Error> {
    let at_ms = at.as_millisecond();
    query!(
        "UPDATE tasks SET completed_at_ms = ?1 WHERE id = ?2",
        at_ms,
        task.0
    )
    .execute(&mut *connection)
    .await?;
    end_claim(connection, task, None, at).await
}
