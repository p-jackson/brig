use std::collections::BTreeMap;

use brig_proto::worker::{
    self, ChecksRequest, ImplementRequest, OpenedRequest, PlanRequest, ReportRequest,
    SelfReviewRequest, VerdictRequest,
};

use crate::change::planned_changes;
use crate::pull_request::opened_changes;
use crate::review::given_reviews;
use crate::verdict::changes_in_verdict;
use crate::words::words;
use crate::{
    AttachmentId, AttachmentLabel, BranchName, ChangeKey, ChecksResult, CommitId, GivenReview,
    GivenVerdict, Malformed, PlannedChange, PullRequest, Recommendation, Reviewer, TaskId,
    TaskKind,
};

/// A Worker's statement that a Stage has ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Move {
    /// The plan is written.
    Plan,
    /// The report is handed in, which completes the Task.
    Report,
    /// A Change is built.
    Implement,
    /// The repository's checks ran on a Change.
    Checks,
    /// Every required reviewer looked at a Change.
    SelfReview,
    /// What to do with the Changes is recommended.
    Verdict,
    /// The pull requests are open, which completes the Task.
    Opened,
}

words!(only Move {
    Plan = "plan",
    Report = "report",
    Implement = "implement",
    Checks = "checks",
    SelfReview = "self-review",
    Verdict = "verdict",
    Opened = "opened",
});

impl Move {
    /// The label of the Attachments the Move rests on. None for one that rests on none.
    #[must_use]
    pub const fn rests_on(self) -> Option<AttachmentLabel> {
        Some(match self {
            Self::Opened => return None,
            Self::Plan => AttachmentLabel::Plan,
            Self::Report => AttachmentLabel::Report,
            Self::Implement => AttachmentLabel::Evidence,
            Self::Checks => AttachmentLabel::Checks,
            Self::SelfReview => AttachmentLabel::SelfReview,
            Self::Verdict => AttachmentLabel::VerdictReasons,
        })
    }
}

impl From<Move> for worker::Move {
    fn from(value: Move) -> Self {
        match value {
            Move::Plan => Self::Plan,
            Move::Report => Self::Report,
            Move::Implement => Self::Implement,
            Move::Checks => Self::Checks,
            Move::SelfReview => Self::SelfReview,
            Move::Verdict => Self::Verdict,
            Move::Opened => Self::Opened,
        }
    }
}

/// The values a Move carries beside its Attachment.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MoveValues {
    /// Those of a plan: its Changes in order, the lowest first. A report Task has none.
    Plan(Vec<PlannedChange>),
    /// Those of a report.
    Report(ReportedWork),
    /// Those of an implement Move.
    Implement(BuiltChange),
    /// Those of a checks Move.
    Checks(CheckedChange),
    /// Those of a Self-review Move.
    SelfReview(ReviewedChange),
    /// Those of a Verdict Move.
    Verdict(GivenVerdict),
    /// Those of an `Opened` Move: the pull request each Change became.
    Opened(BTreeMap<ChangeKey, PullRequest>),
}

/// What a Worker says of a Change it built.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BuiltChange {
    /// The key of the Change.
    pub change: ChangeKey,
    /// The commit its own diff starts from. None stands for the recorded head of the Change below.
    pub base: Option<CommitId>,
    /// The commit it ends at.
    pub head: CommitId,
}

/// What a Worker says of the repository's checks on a Change.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CheckedChange {
    /// The key of the Change.
    pub change: ChangeKey,
    /// The commit they ran on.
    pub commit: CommitId,
    /// What they said.
    pub result: ChecksResult,
}

/// What the reviewers of a Worker say of a Change.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReviewedChange {
    /// The key of the Change.
    pub change: ChangeKey,
    /// What each of them says.
    pub reviews: BTreeMap<Reviewer, GivenReview>,
}

/// What a Worker hands in beside its report.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ReportedWork {
    /// A commit to keep for the Operator.
    pub commit: Option<CommitId>,
    /// The prototype branch it pushed.
    pub branch: Option<BranchName>,
}

/// A Move as a Worker makes it. Two that are equal are the same Move made twice.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewMove {
    /// The Task whose Stage has ended.
    pub task: TaskId,
    /// Which Move it is, with its values.
    pub values: MoveValues,
    /// The Attachment it rests on. None for a Self-review, which has one with each review, and for
    /// an `Opened` Move.
    pub attachment: Option<AttachmentId>,
}

impl NewMove {
    /// Which Move it is.
    #[must_use]
    pub const fn kind(&self) -> Move {
        match self.values {
            MoveValues::Plan(_) => Move::Plan,
            MoveValues::Report(_) => Move::Report,
            MoveValues::Implement(_) => Move::Implement,
            MoveValues::Checks(_) => Move::Checks,
            MoveValues::SelfReview(_) => Move::SelfReview,
            MoveValues::Verdict(_) => Move::Verdict,
            MoveValues::Opened(_) => Move::Opened,
        }
    }

    /// The same Move with this base, when it is an implement Move.
    #[must_use]
    pub fn on(&self, base: &CommitId) -> Self {
        let mut made = self.clone();
        if let MoveValues::Implement(built) = &mut made.values {
            built.base = Some(base.clone());
        }
        made
    }

    /// The Attachments it rests on, each of them once.
    #[must_use]
    pub fn attachments(&self) -> Vec<AttachmentId> {
        let of_reviews = match &self.values {
            MoveValues::SelfReview(reviewed) => Some(&reviewed.reviews),
            _ => None,
        };
        let of_reviews = of_reviews.into_iter().flat_map(BTreeMap::values);
        let of_reviews = of_reviews.map(|review| review.attachment);
        let mut attachments: Vec<_> = self.attachment.into_iter().chain(of_reviews).collect();
        attachments.sort_unstable_by_key(|attachment| attachment.0);
        attachments.dedup();
        attachments
    }

    /// The key of the one Change it is about. None for a Move about the whole Task.
    #[must_use]
    pub const fn change(&self) -> Option<&ChangeKey> {
        match &self.values {
            MoveValues::Plan(_)
            | MoveValues::Report(_)
            | MoveValues::Verdict(_)
            | MoveValues::Opened(_) => None,
            MoveValues::Implement(built) => Some(&built.change),
            MoveValues::Checks(checked) => Some(&checked.change),
            MoveValues::SelfReview(reviewed) => Some(&reviewed.change),
        }
    }

    /// The Changes of a plan. Empty for every other Move.
    #[must_use]
    pub fn changes(&self) -> &[PlannedChange] {
        match &self.values {
            MoveValues::Plan(changes) => changes,
            _ => &[],
        }
    }

    /// What it recommends to do with the Changes. None for every Move but a Verdict.
    #[must_use]
    pub fn recommendation(&self) -> Option<Recommendation> {
        self.verdict().map(|verdict| verdict.recommendation)
    }

    /// The Verdict it gives. None for every other Move.
    #[must_use]
    pub const fn verdict(&self) -> Option<&GivenVerdict> {
        match &self.values {
            MoveValues::Verdict(verdict) => Some(verdict),
            _ => None,
        }
    }

    /// The commit to keep with a report. None for every other Move.
    #[must_use]
    pub const fn commit_to_keep(&self) -> Option<&CommitId> {
        match &self.values {
            MoveValues::Report(work) => work.commit.as_ref(),
            _ => None,
        }
    }

    /// The kind of Task the Move is for.
    #[must_use]
    pub fn task_kind(&self) -> TaskKind {
        match &self.values {
            MoveValues::Plan(changes) if changes.is_empty() => TaskKind::Report,
            MoveValues::Report(_) => TaskKind::Report,
            _ => TaskKind::PullRequest,
        }
    }

    /// Whether this is an accepted Move made again. One that names no base is, whatever base the
    /// accepted one was given.
    #[must_use]
    pub fn repeats(&self, accepted: &Self) -> bool {
        match (&self.values, &accepted.values) {
            (MoveValues::Implement(made), MoveValues::Implement(before)) if made.base.is_none() => {
                let is_same_change = made.change == before.change && made.head == before.head;
                is_same_change
                    && self.task == accepted.task
                    && self.attachment == accepted.attachment
            }
            _ => self == accepted,
        }
    }
}

impl TryFrom<PlanRequest> for NewMove {
    type Error = Malformed;

    fn try_from(request: PlanRequest) -> Result<Self, Malformed> {
        Ok(Self {
            task: TaskId(request.task_id),
            values: MoveValues::Plan(planned_changes(request.changes)?),
            attachment: Some(AttachmentId(request.plan_attachment_id)),
        })
    }
}

impl TryFrom<ImplementRequest> for NewMove {
    type Error = Malformed;

    fn try_from(request: ImplementRequest) -> Result<Self, Malformed> {
        let base = request.base.as_deref();
        Ok(Self {
            task: TaskId(request.task_id),
            values: MoveValues::Implement(BuiltChange {
                change: ChangeKey::from_field("change", request.change)?,
                base: base
                    .map(|base| CommitId::from_field("base", base))
                    .transpose()?,
                head: CommitId::from_field("head", &request.head)?,
            }),
            attachment: Some(AttachmentId(request.evidence_attachment_id)),
        })
    }
}

impl TryFrom<ChecksRequest> for NewMove {
    type Error = Malformed;

    fn try_from(request: ChecksRequest) -> Result<Self, Malformed> {
        let result = ChecksResult::from_worker(request.result());
        Ok(Self {
            task: TaskId(request.task_id),
            values: MoveValues::Checks(CheckedChange {
                change: ChangeKey::from_field("change", request.change)?,
                commit: CommitId::from_field("commit", &request.commit)?,
                result: result.ok_or(Malformed::Unspecified { field: "result" })?,
            }),
            attachment: Some(AttachmentId(request.checks_attachment_id)),
        })
    }
}

impl TryFrom<SelfReviewRequest> for NewMove {
    type Error = Malformed;

    fn try_from(request: SelfReviewRequest) -> Result<Self, Malformed> {
        Ok(Self {
            task: TaskId(request.task_id),
            values: MoveValues::SelfReview(ReviewedChange {
                change: ChangeKey::from_field("change", request.change)?,
                reviews: given_reviews(request.results)?,
            }),
            attachment: None,
        })
    }
}

impl TryFrom<VerdictRequest> for NewMove {
    type Error = Malformed;

    fn try_from(request: VerdictRequest) -> Result<Self, Malformed> {
        let recommendation = Recommendation::from_worker(request.recommendation());
        let field = "recommendation";
        Ok(Self {
            task: TaskId(request.task_id),
            values: MoveValues::Verdict(GivenVerdict {
                recommendation: recommendation.ok_or(Malformed::Unspecified { field })?,
                changes: changes_in_verdict(request.changes)?,
            }),
            attachment: Some(AttachmentId(request.reasons_attachment_id)),
        })
    }
}

impl TryFrom<OpenedRequest> for NewMove {
    type Error = Malformed;

    fn try_from(request: OpenedRequest) -> Result<Self, Malformed> {
        Ok(Self {
            task: TaskId(request.task_id),
            values: MoveValues::Opened(opened_changes(request.changes)?),
            attachment: None,
        })
    }
}

impl TryFrom<ReportRequest> for NewMove {
    type Error = Malformed;

    fn try_from(request: ReportRequest) -> Result<Self, Malformed> {
        let commit = request.commit.as_deref();
        let branch = request.branch.as_deref();
        Ok(Self {
            task: TaskId(request.task_id),
            values: MoveValues::Report(ReportedWork {
                commit: commit
                    .map(|commit| CommitId::from_field("commit", commit))
                    .transpose()?,
                branch: branch
                    .map(|branch| branch.parse().map_err(Malformed::BranchName))
                    .transpose()?,
            }),
            attachment: Some(AttachmentId(request.report_attachment_id)),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::NotABranchName;

    #[test]
    fn a_report_names_its_commit_and_its_branch_in_full() {
        let request = |commit: Option<&str>, branch: Option<&str>| ReportRequest {
            task_id: 1,
            report_attachment_id: 2,
            commit: commit.map(Into::into),
            branch: branch.map(Into::into),
        };
        let made = |commit, branch| NewMove::try_from(request(commit, branch));
        let bare = made(None, None).unwrap();
        assert_eq!(bare.values, MoveValues::Report(ReportedWork::default()));
        assert_eq!(bare.attachment, Some(AttachmentId(2)));
        let id = "a".repeat(40);
        let whole = made(Some(&id), Some("try/cache")).unwrap();
        assert_eq!(whole.task_kind(), TaskKind::Report);
        assert_eq!(whole.commit_to_keep().map(CommitId::as_str), Some(&*id));
        assert!(whole.repeats(&whole));
        for other in [
            &bare,
            &made(Some(&id), None).unwrap(),
            &made(None, Some("try/cache")).unwrap(),
        ] {
            assert!(!whole.repeats(other));
        }
        let field = "commit";
        for commit in ["", "HEAD", "aaaa"] {
            let refused = made(Some(commit), None);
            assert_eq!(refused, Err(Malformed::CommitId { field }));
        }
        for (branch, why) in [
            ("", NotABranchName::Shape),
            ("--force", NotABranchName::Shape),
            ("refs/heads/a", NotABranchName::WholeRef),
        ] {
            let refused = made(None, Some(branch));
            assert_eq!(refused, Err(Malformed::BranchName(why)));
        }
    }

    fn implement(base: Option<&str>, head: &str) -> ImplementRequest {
        ImplementRequest {
            task_id: 1,
            change: "api".into(),
            base: base.map(Into::into),
            head: head.into(),
            evidence_attachment_id: 2,
        }
    }

    #[test]
    fn an_implement_move_names_its_commits_in_full() {
        let (base, head) = ("a".repeat(40), "b".repeat(40));
        for (base, head, field) in [
            (Some("main"), &*head, "base"),
            (Some(""), &head, "base"),
            (Some(&*base), "HEAD", "head"),
            (None, "", "head"),
        ] {
            let refused = NewMove::try_from(implement(base, head));
            assert_eq!(refused, Err(Malformed::CommitId { field }));
        }
        let made = NewMove::try_from(implement(Some(&base), &head)).unwrap();
        assert_eq!(made.kind(), Move::Implement);
        assert_eq!(made.task_kind(), TaskKind::PullRequest);
    }

    #[test]
    fn an_implement_move_with_no_base_repeats_one_that_was_given_its_base() {
        let (base, head) = ("a".repeat(40), "b".repeat(40));
        let made = |base, head: &str| NewMove::try_from(implement(base, head)).unwrap();
        let accepted = made(Some(&*base), &head);
        assert!(accepted.repeats(&accepted));
        assert!(made(None, &head).repeats(&accepted));
        assert!(!made(Some(&*head), &head).repeats(&accepted));
        assert!(!made(None, &base).repeats(&accepted));
        let other = NewMove {
            attachment: Some(AttachmentId(3)),
            ..made(None, &head)
        };
        assert!(!other.repeats(&accepted));
    }

    #[test]
    fn a_checks_move_names_a_commit_in_full_and_a_result() {
        let request = ChecksRequest {
            task_id: 1,
            change: "api".into(),
            commit: "a".repeat(40),
            result: worker::ChecksResult::NoneFound.into(),
            checks_attachment_id: 2,
        };
        let made = NewMove::try_from(request.clone()).unwrap();
        assert_eq!(made.kind(), Move::Checks);
        assert_eq!(made.task_kind(), TaskKind::PullRequest);
        assert_eq!(made.attachments(), [AttachmentId(2)]);
        let short = ChecksRequest {
            commit: "aaaa".into(),
            ..request.clone()
        };
        let field = "commit";
        assert_eq!(NewMove::try_from(short), Err(Malformed::CommitId { field }));
        for result in [0, 4] {
            let unknown = ChecksRequest {
                result,
                ..request.clone()
            };
            let field = "result";
            let refused = NewMove::try_from(unknown);
            assert_eq!(refused, Err(Malformed::Unspecified { field }));
        }
    }

    #[test]
    fn a_self_review_repeats_one_with_the_same_results_in_another_order() {
        let result = |reviewer: worker::Reviewer, attachment_id| worker::ReviewerResult {
            reviewer: reviewer.into(),
            result: worker::ReviewResult::Pass.into(),
            attachment_id,
        };
        let made = |results| {
            let request = SelfReviewRequest {
                task_id: 1,
                change: "api".into(),
                results,
            };
            NewMove::try_from(request).unwrap()
        };
        let code = result(worker::Reviewer::Code, 6);
        let security = result(worker::Reviewer::Security, 5);
        let accepted = made(vec![code, security]);
        assert_eq!(accepted.kind(), Move::SelfReview);
        assert_eq!(accepted.attachments(), [AttachmentId(5), AttachmentId(6)]);
        assert!(made(vec![security, code]).repeats(&accepted));
        assert!(!made(vec![code]).repeats(&accepted));
        assert_eq!(made(vec![]).attachments(), []);
    }

    #[test]
    fn every_word_is_read_back() {
        for &word in Move::WORDS {
            assert_eq!(word.parse().map(Move::as_str), Ok(word));
        }
    }
}
