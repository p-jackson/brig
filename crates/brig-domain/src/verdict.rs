use std::collections::{BTreeMap, BTreeSet};
use std::iter;

use brig_proto::host;
use brig_proto::worker::{self, Refusal, RefusalReason};
use serde::{Deserialize, Serialize};

use crate::change::CHANGES_OF_A_PLAN;
use crate::task::check_count;
use crate::text::one_line;
use crate::words::words;
use crate::{
    ChangeKey, ChangeProgress, ChangeValues, CommitId, DroppedChange, Malformed, RiskLevel,
};

const MOST_FILES: usize = 50;
const LONGEST_PATH: u32 = 1_024;

/// What a Worker recommends to do with the Changes of its Task.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Recommendation {
    /// Open the pull requests.
    Open,
    /// Have the Operator review the Changes before that.
    ReviewFirst,
}

words!(Recommendation {
    Open = "open",
    ReviewFirst = "review-first",
});

/// Why the Operator has to review a Task before its pull requests are opened.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Cause {
    /// The Risk Level of a Change is high.
    HighRisk,
    /// A Change touches a Sensitive Area.
    SensitiveArea,
    /// A Judgement Call was made in a Change.
    JudgementCall,
    /// A Change does not meet a criterion it should.
    CriterionNotMet,
    /// A blocking finding on a Change is still open.
    FindingOpen,
    /// A Change used all its rounds.
    RoundsExhausted,
    /// A Watched Path matched a file of a Change.
    WatchedPath,
    /// A Change is not through.
    NotThrough,
    /// The Task was sent back before under the same Claim.
    SentBack,
    /// The Task was approved before under the same Claim, and a later Move dropped the approval.
    ApprovalDropped,
    /// The base of the lowest Change could not be checked against `origin`.
    BaseNotChecked,
}

words!(Cause {
    HighRisk = "high-risk",
    SensitiveArea = "sensitive-area",
    JudgementCall = "judgement-call",
    CriterionNotMet = "criterion-not-met",
    FindingOpen = "finding-open",
    RoundsExhausted = "rounds-exhausted",
    WatchedPath = "watched-path",
    NotThrough = "not-through",
    SentBack = "sent-back",
    ApprovalDropped = "approval-dropped",
    BaseNotChecked = "base-not-checked",
});

impl Cause {
    /// Whether the Coordinator finds it by itself, and not from what the Worker said.
    #[must_use]
    pub const fn is_found_by_coordinator(self) -> bool {
        matches!(
            self,
            Self::WatchedPath
                | Self::NotThrough
                | Self::SentBack
                | Self::ApprovalDropped
                | Self::BaseNotChecked
        )
    }

    const fn is_stated_in_a_verdict(self) -> bool {
        matches!(
            self,
            Self::CriterionNotMet | Self::FindingOpen | Self::RoundsExhausted
        )
    }
}

/// A Change and the commit of it that a Verdict covers.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CoveredCommit {
    /// The key of the Change.
    pub change: ChangeKey,
    /// The commit.
    pub commit: CommitId,
}

/// The commit of every Change that a Verdict names, which is what pull requests may be opened from.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct CoveredCommits(Vec<CoveredCommit>);

impl CoveredCommits {
    /// The commits of these Changes of one Verdict, in the order they come in. Gives the first
    /// Change that has none when the Verdict names one that is not built.
    pub fn of<'a>(
        changes: impl IntoIterator<Item = (&'a ChangeKey, &'a ChangeInVerdict)>,
    ) -> Result<Self, &'a ChangeKey> {
        let covered = changes.into_iter().map(|(change, stated)| {
            let commit = stated.commit.clone().ok_or(change)?;
            let change = change.clone();
            Ok(CoveredCommit { change, commit })
        });
        covered.collect::<Result<_, _>>().map(Self)
    }

    /// Each Change with its commit.
    #[must_use]
    pub fn as_slice(&self) -> &[CoveredCommit] {
        &self.0
    }
}

impl IntoIterator for CoveredCommits {
    type Item = CoveredCommit;
    type IntoIter = std::vec::IntoIter<CoveredCommit>;

    fn into_iter(self) -> Self::IntoIter {
        self.0.into_iter()
    }
}

/// What a Verdict says of one Change.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChangeInVerdict {
    /// The commit it covers. None for a Change that is not built.
    pub commit: Option<CommitId>,
    /// Whether the Operator should read it.
    pub should_be_read: bool,
    /// The files of it to read, each in one line exactly as it was sent.
    pub files: Vec<String>,
    /// The causes that only the Worker can say.
    pub causes: BTreeSet<Cause>,
}

impl TryFrom<worker::ChangeInVerdict> for ChangeInVerdict {
    type Error = Malformed;

    fn try_from(sent: worker::ChangeInVerdict) -> Result<Self, Malformed> {
        let mut causes = BTreeSet::new();
        for cause in sent.causes {
            let cause = worker::Cause::try_from(cause).ok();
            let stated = cause.and_then(Cause::from_worker);
            let stated = stated.filter(|cause| cause.is_stated_in_a_verdict());
            if !causes.insert(stated.ok_or(Malformed::CauseNotStated)?) {
                return Err(Malformed::Twice { field: "causes" });
            }
        }
        let field = "files";
        check_count(field, 0..=MOST_FILES, sent.files.len())?;
        if !sent.files.is_empty() && (sent.commit.is_none() || !sent.should_be_read) {
            return Err(Malformed::NothingToRead);
        }
        let mut files = Vec::with_capacity(sent.files.len());
        for file in sent.files {
            let file = one_line(field, file, LONGEST_PATH)?;
            if files.contains(&file) {
                return Err(Malformed::Twice { field });
            }
            files.push(file);
        }
        let commit = sent.commit.as_deref();
        Ok(Self {
            commit: commit
                .map(|commit| CommitId::from_field("commit", commit))
                .transpose()?,
            should_be_read: sent.should_be_read,
            files,
            causes,
        })
    }
}

pub fn changes_in_verdict(
    sent: Vec<worker::ChangeInVerdict>,
) -> Result<BTreeMap<ChangeKey, ChangeInVerdict>, Malformed> {
    let (_, most) = CHANGES_OF_A_PLAN.into_inner();
    check_count("changes", 1..=most, sent.len())?;
    let mut changes = BTreeMap::new();
    for mut change in sent {
        let key = std::mem::take(&mut change.change);
        let key = ChangeKey::from_field("change", key)?;
        let refused = |reason: Malformed| Malformed::InChange {
            key: key.clone(),
            reason: Box::new(reason),
        };
        let change = change.try_into().map_err(refused)?;
        if changes.contains_key(&key) {
            return Err(refused(Malformed::Twice { field: "change" }));
        }
        changes.insert(key, change);
    }
    Ok(changes)
}

/// The causes that one Change, or the Task as a whole, gives for the Operator's review.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CausesOfChange {
    /// The key of the Change. None for those of the Task as a whole.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub change: Option<ChangeKey>,
    /// The causes, at least one.
    pub causes: BTreeSet<Cause>,
}

impl CausesOfChange {
    fn told_apart(
        self,
        on_the_wire: impl Fn(Cause) -> i32,
    ) -> (Option<String>, Vec<i32>, Vec<i32>) {
        let (found, said): (Vec<_>, Vec<_>) = self
            .causes
            .into_iter()
            .partition(|cause| cause.is_found_by_coordinator());
        let said = said.into_iter().map(&on_the_wire).collect();
        let found = found.into_iter().map(&on_the_wire).collect();
        (self.change.map(|key| key.to_string()), said, found)
    }
}

impl From<CausesOfChange> for worker::CausesOfChange {
    fn from(causes: CausesOfChange) -> Self {
        let on_the_wire = |cause| worker::Cause::from(cause).into();
        let (change, said_by_worker, found_by_coordinator) = causes.told_apart(on_the_wire);
        Self {
            change,
            said_by_worker,
            found_by_coordinator,
        }
    }
}

impl From<CausesOfChange> for host::CausesOfChange {
    fn from(causes: CausesOfChange) -> Self {
        let on_the_wire = |cause| host::Cause::from(cause).into();
        let (change, said_by_worker, found_by_coordinator) = causes.told_apart(on_the_wire);
        Self {
            change,
            said_by_worker,
            found_by_coordinator,
        }
    }
}

/// What the Coordinator marked a Claim with. A mark lasts as long as the Claim, and each is a cause
/// for the Operator's review of the Task as a whole.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ClaimMarks {
    /// Whether the Operator sent the Task back.
    pub was_sent_back: bool,
    /// Whether a Move dropped an approval of the Operator's.
    pub was_approval_dropped: bool,
}

impl ClaimMarks {
    fn causes(self) -> BTreeSet<Cause> {
        [
            (Cause::SentBack, self.was_sent_back),
            (Cause::ApprovalDropped, self.was_approval_dropped),
        ]
        .into_iter()
        .filter_map(|(cause, is_there)| is_there.then_some(cause))
        .collect()
    }
}

/// What a Worker says in its Verdict.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GivenVerdict {
    /// What it recommends.
    pub recommendation: Recommendation,
    /// What it says of each Change.
    pub changes: BTreeMap<ChangeKey, ChangeInVerdict>,
}

impl GivenVerdict {
    /// Whether it may be accepted on the Changes of its Task as they are, the lowest first, and on
    /// those that a later plan dropped, under a Claim with these marks. Gives every cause for the
    /// Operator's review, which are none for one that is to open. Those of the Task as a whole come
    /// first, and those of the dropped Changes last.
    pub fn judged_on(
        &self,
        changes: &[ChangeProgress],
        dropped: &[DroppedChange],
        marks: ClaimMarks,
    ) -> Result<Vec<CausesOfChange>, Box<Refusal>> {
        self.check_keys(changes)?;
        let causes = self.causes_on(changes, dropped, marks);
        match self.recommendation {
            Recommendation::Open if !causes.is_empty() => {
                let causes = causes.into_iter().map(Into::into);
                let refusal = Refusal::from(RefusalReason::CauseForReview);
                return Err(refusal.because_of(causes).into());
            }
            Recommendation::ReviewFirst if causes.is_empty() => {
                return Err(Refusal::from(RefusalReason::NoCauseForReview).into());
            }
            Recommendation::Open | Recommendation::ReviewFirst => {}
        }
        self.check_commits(changes)?;
        Ok(causes)
    }

    fn check_keys(&self, changes: &[ChangeProgress]) -> Result<(), Box<Refusal>> {
        let is_there = |key: &ChangeKey| changes.iter().any(|change| change.key == *key);
        if let Some(unknown) = self.changes.keys().find(|key| !is_there(key)) {
            let refusal = Refusal::from(RefusalReason::NoSuchChange).naming("change");
            return Err(refusal.of_change(unknown.as_str()).into());
        }
        let is_left_out = |change: &&ChangeProgress| !self.changes.contains_key(&change.key);
        if let Some(change) = changes.iter().find(is_left_out) {
            let refusal = Refusal::from(RefusalReason::ChangeLeftOut);
            return Err(refusal.of_change(change.key.as_str()).into());
        }
        Ok(())
    }

    fn causes_on(
        &self,
        changes: &[ChangeProgress],
        dropped: &[DroppedChange],
        marks: ClaimMarks,
    ) -> Vec<CausesOfChange> {
        let of_the_task = CausesOfChange {
            change: None,
            causes: marks.causes(),
        };
        let causes = changes.iter().map(|change| {
            let stated = self.changes.get(&change.key);
            let stated = stated.into_iter().flat_map(|stated| &stated.causes);
            CausesOfChange {
                change: Some(change.key.clone()),
                causes: change.causes().into_iter().chain(stated.copied()).collect(),
            }
        });
        let kept = dropped.iter().map(|dropped| CausesOfChange {
            change: Some(dropped.key.clone()),
            causes: dropped.causes(),
        });
        let causes = iter::once(of_the_task).chain(causes).chain(kept);
        causes.filter(|causes| !causes.causes.is_empty()).collect()
    }

    fn check_commits(&self, changes: &[ChangeProgress]) -> Result<(), Box<Refusal>> {
        let mut not_built: Option<&ChangeProgress> = None;
        let mut is_all_through = true;
        for change in changes {
            if not_built.is_none() && !change.is_implemented() {
                not_built = Some(change);
                if is_all_through {
                    return Err(not_implemented(change));
                }
            }
            is_all_through &= change.stage().is_none();
            let stated = self.changes.get(&change.key);
            let named = stated.and_then(|stated| stated.commit.as_ref());
            match (not_built, named) {
                (Some(_), None) => {}
                (Some(not_built), Some(_)) => return Err(not_implemented(not_built)),
                (None, Some(commit)) => change.takes_commit(commit)?,
                (None, None) => {
                    let refusal = Refusal::from(RefusalReason::CommitLeftOut).naming("commit");
                    return Err(refusal.of_change(change.key.as_str()).into());
                }
            }
        }
        Ok(())
    }
}

fn not_implemented(change: &ChangeProgress) -> Box<Refusal> {
    let refusal = Refusal::from(RefusalReason::ChangeNotImplemented);
    refusal.of_change(change.key.as_str()).into()
}

impl ChangeProgress {
    fn causes(&self) -> BTreeSet<Cause> {
        let mut causes = self.values.causes(self.is_watched);
        if self.stage().is_some() {
            causes.insert(Cause::NotThrough);
        }
        if self.commits.as_ref().is_some_and(|it| it.is_base_unchecked) {
            causes.insert(Cause::BaseNotChecked);
        }
        causes
    }
}

impl ChangeValues {
    pub(crate) fn causes(&self, is_watched: bool) -> BTreeSet<Cause> {
        let has_an_area =
            !self.sensitive_areas.is_empty() || !self.custom_sensitive_areas.is_empty();
        [
            (Cause::HighRisk, self.risk_level == RiskLevel::High),
            (Cause::SensitiveArea, has_an_area),
            (Cause::JudgementCall, !self.judgement_calls.is_empty()),
            (Cause::WatchedPath, is_watched),
        ]
        .into_iter()
        .filter_map(|(cause, is_there)| is_there.then_some(cause))
        .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::progress::tests::{implemented, planned, through};
    use crate::split::tests::{call, dropped};
    use crate::{JudgementCall, JudgementCallKind, SensitiveArea};

    fn sent(change: &str, commit: Option<char>) -> worker::ChangeInVerdict {
        worker::ChangeInVerdict {
            change: change.into(),
            commit: commit.map(|digit| digit.to_string().repeat(40)),
            should_be_read: commit.is_some(),
            ..Default::default()
        }
    }

    fn verdict(
        recommendation: Recommendation,
        changes: Vec<worker::ChangeInVerdict>,
    ) -> GivenVerdict {
        GivenVerdict {
            recommendation,
            changes: changes_in_verdict(changes).unwrap(),
        }
    }

    fn refused(verdict: &GivenVerdict, changes: &[ChangeProgress]) -> (RefusalReason, String) {
        let refusal = verdict
            .judged_on(changes, &[], ClaimMarks::default())
            .unwrap_err();
        (refusal.reason(), refusal.change().into())
    }

    fn causes_of(judged: &[CausesOfChange]) -> Vec<(&str, Vec<Cause>)> {
        let causes = judged.iter();
        causes
            .map(|on| {
                let change = on.change.as_ref().map_or("", ChangeKey::as_str);
                (change, on.causes.iter().copied().collect())
            })
            .collect()
    }

    type Alter<'a> = &'a dyn Fn(&mut ChangeProgress);
    type AlterDropped<'a> = &'a dyn Fn(&mut DroppedChange);

    use Recommendation::{Open, ReviewFirst};

    #[test]
    fn a_verdict_to_open_is_accepted_when_every_change_is_through_and_nothing_stands_against_it() {
        let changes = [through("schema"), through("api")];
        let both = vec![sent("api", Some('a')), sent("schema", Some('a'))];
        let open = verdict(Open, both.clone());
        assert_eq!(
            open.judged_on(&changes, &[], ClaimMarks::default()),
            Ok(vec![])
        );
        let review = verdict(ReviewFirst, both);
        let no_cause = (RefusalReason::NoCauseForReview, String::new());
        assert_eq!(refused(&review, &changes), no_cause);
    }

    #[test]
    fn each_cause_alone_refuses_open_and_allows_review_first() {
        let call = JudgementCall {
            kind: JudgementCallKind::Design,
            chosen: "Two".into(),
            rejected: "One".into(),
        };
        let declared: [(Cause, Alter<'_>); 7] = [
            (Cause::HighRisk, &|change| {
                change.values.risk_level = RiskLevel::High;
            }),
            (Cause::SensitiveArea, &|change| {
                change.values.sensitive_areas = [SensitiveArea::Money].into();
            }),
            (Cause::SensitiveArea, &|change| {
                change.values.custom_sensitive_areas = ["tax-rules".into()].into();
            }),
            (Cause::JudgementCall, &|change| {
                change.values.judgement_calls = vec![call.clone()];
            }),
            (Cause::WatchedPath, &|change| change.is_watched = true),
            (Cause::NotThrough, &|change| change.checks = None),
            (Cause::BaseNotChecked, &|change| {
                change.commits.as_mut().unwrap().is_base_unchecked = true;
            }),
        ];
        for (cause, change) in declared {
            let mut above = through("api");
            change(&mut above);
            let changes = [through("schema"), above];
            let both = vec![sent("schema", Some('a')), sent("api", Some('a'))];
            let refusal =
                verdict(Open, both.clone()).judged_on(&changes, &[], ClaimMarks::default());
            let refusal = refusal.unwrap_err();
            assert_eq!(refusal.reason(), RefusalReason::CauseForReview);
            let judged = verdict(ReviewFirst, both)
                .judged_on(&changes, &[], ClaimMarks::default())
                .unwrap();
            let on_the_wire = judged.iter().cloned().map(worker::CausesOfChange::from);
            assert!(refusal.causes.into_iter().eq(on_the_wire));
            let causes = causes_of(&judged);
            let [("api", causes)] = &causes[..] else {
                panic!("{cause:?}: {causes:?}");
            };
            assert!(causes.contains(&cause), "{cause:?}: {causes:?}");
            let more = causes.iter().find(|&&other| other != cause);
            let is_expected = more.is_none_or(|&more| more == Cause::NotThrough);
            assert!(is_expected, "{cause:?}: {causes:?}");
        }
        for cause in [
            Cause::CriterionNotMet,
            Cause::FindingOpen,
            Cause::RoundsExhausted,
        ] {
            let mut stated = sent("api", Some('a'));
            stated.causes = vec![worker::Cause::from(cause).into()];
            let changes = [through("api")];
            let refusal = refused(&verdict(Open, vec![stated.clone()]), &changes);
            assert_eq!(refusal.0, RefusalReason::CauseForReview);
            let judged =
                verdict(ReviewFirst, vec![stated]).judged_on(&changes, &[], ClaimMarks::default());
            assert_eq!(causes_of(&judged.unwrap()), [("api", vec![cause])]);
        }
    }

    #[test]
    fn a_task_whose_claim_has_a_mark_is_never_to_open() {
        let changes = [through("schema"), through("api")];
        let both = vec![sent("schema", Some('a')), sent("api", Some('a'))];
        for (was_sent_back, was_approval_dropped, causes) in [
            (true, false, vec![Cause::SentBack]),
            (false, true, vec![Cause::ApprovalDropped]),
            (true, true, vec![Cause::SentBack, Cause::ApprovalDropped]),
        ] {
            let marks = ClaimMarks {
                was_sent_back,
                was_approval_dropped,
            };
            let judged = verdict(ReviewFirst, both.clone()).judged_on(&changes, &[], marks);
            assert_eq!(causes_of(&judged.unwrap()), [("", causes.clone())]);
            let refusal = verdict(Open, both.clone()).judged_on(&changes, &[], marks);
            let refusal = refusal.unwrap_err();
            assert_eq!(refusal.reason(), RefusalReason::CauseForReview);
            let found = causes.into_iter().map(worker::Cause::from);
            let of_the_task = worker::CausesOfChange {
                change: None,
                said_by_worker: vec![],
                found_by_coordinator: found.map(Into::into).collect(),
            };
            assert_eq!(refusal.causes, [of_the_task]);
        }
    }

    #[test]
    fn a_dropped_change_still_gives_its_causes_and_needs_no_entry() {
        let changes = [through("schema")];
        let one = vec![sent("schema", Some('a'))];
        let judged = |verdict: &GivenVerdict, gone: DroppedChange| {
            let judged = verdict.judged_on(
                &changes,
                &[dropped("web", |_| ()), gone],
                ClaimMarks::default(),
            );
            judged.map_err(|refusal| (refusal.reason(), refusal.causes))
        };
        let alters: [(Cause, AlterDropped<'_>); 5] = [
            (Cause::HighRisk, &|gone| {
                gone.values.risk_level = RiskLevel::High;
            }),
            (Cause::SensitiveArea, &|gone| {
                gone.values.sensitive_areas = [SensitiveArea::Money].into();
            }),
            (Cause::SensitiveArea, &|gone| {
                gone.values.custom_sensitive_areas = ["tax-rules".into()].into();
            }),
            (Cause::JudgementCall, &|gone| {
                gone.values.judgement_calls = vec![call("Two")];
            }),
            (Cause::WatchedPath, &|gone| gone.is_watched = true),
        ];
        for (cause, alter) in alters {
            let kept = judged(&verdict(ReviewFirst, one.clone()), dropped("api", alter));
            let kept = kept.unwrap();
            assert_eq!(causes_of(&kept), [("api", vec![cause])]);
            let refused = judged(&verdict(Open, one.clone()), dropped("api", alter));
            let causes = kept.into_iter().map(Into::into).collect();
            assert_eq!(refused, Err((RefusalReason::CauseForReview, causes)));
        }
        let medium = |gone: &mut DroppedChange| gone.values.risk_level = RiskLevel::Medium;
        let open = verdict(Open, one.clone());
        assert_eq!(judged(&open, dropped("api", medium)), Ok(vec![]));
        let both = verdict(ReviewFirst, vec![one[0].clone(), sent("api", None)]);
        let refused = judged(&both, dropped("api", |gone| gone.is_watched = true));
        assert_eq!(refused.unwrap_err().0, RefusalReason::NoSuchChange);
    }

    #[test]
    fn the_refusal_tells_who_said_each_cause_and_fits_when_every_change_has_all_of_them() {
        let keys: Vec<_> = (0..12).map(|number| format!("a{number:0>31}")).collect();
        let changes = keys.iter().map(|key| {
            let mut change = planned(key);
            change.values.risk_level = RiskLevel::High;
            change.values.sensitive_areas = [SensitiveArea::Money].into();
            change.values.judgement_calls = vec![JudgementCall {
                kind: JudgementCallKind::Design,
                chosen: "Two".into(),
                rejected: "One".into(),
            }];
            change.is_watched = true;
            change
        });
        let changes: Vec<_> = changes.collect();
        let given = keys.iter().map(|key| worker::ChangeInVerdict {
            causes: vec![4, 5, 6],
            ..sent(key, None)
        });
        let gone = (12..48).map(|number| {
            dropped(&format!("a{number:0>31}"), |dropped| {
                dropped.values = changes[0].values.clone();
                dropped.is_watched = true;
            })
        });
        let gone: Vec<_> = gone.collect();
        let marks = ClaimMarks {
            was_sent_back: true,
            was_approval_dropped: true,
        };
        let refusal = verdict(Open, given.collect()).judged_on(&changes, &gone, marks);
        let every_move = [2, 1, 3, 4, 5, 6].map(|each| worker::Move::try_from(each).unwrap());
        let refusal = refusal.unwrap_err().accepting(every_move);
        assert_eq!(refusal.causes.len(), 49);
        assert_eq!(refusal.causes[0].change, None);
        assert_eq!(refusal.causes[0].found_by_coordinator, [9, 10]);
        for (causes, key) in refusal.causes[1..].iter().zip(keys) {
            assert_eq!(causes.change(), key);
            assert_eq!(causes.said_by_worker, [1, 2, 3, 4, 5, 6]);
            assert_eq!(causes.found_by_coordinator, [7, 8]);
        }
        let status = refusal.status();
        assert!(status.details().len() <= 4_096);
        assert_eq!(Refusal::from_status(&status), Some(refusal));
    }

    #[test]
    fn a_review_needs_the_lowest_change_that_is_not_through_to_be_built_and_none_above_it() {
        let mut stopped = planned("api");
        implemented(&mut stopped, 'b', "two");
        let changes = [through("schema"), stopped, planned("web")];
        let given = |schema, api, web| {
            let changes = vec![sent("schema", schema), sent("api", api), sent("web", web)];
            verdict(ReviewFirst, changes)
        };
        let judged =
            given(Some('a'), Some('b'), None).judged_on(&changes, &[], ClaimMarks::default());
        let not_through = vec![Cause::NotThrough];
        let expected = [("api", not_through.clone()), ("web", not_through)];
        assert_eq!(causes_of(&judged.unwrap()), expected);

        let left_out = RefusalReason::CommitLeftOut;
        let not_the_head = RefusalReason::CommitNotTheHead;
        let not_built = RefusalReason::ChangeNotImplemented;
        for (given, expected) in [
            (given(None, Some('b'), None), (left_out, "schema")),
            (given(Some('a'), None, None), (left_out, "api")),
            (given(Some('b'), Some('b'), None), (not_the_head, "schema")),
            (given(Some('a'), Some('a'), None), (not_the_head, "api")),
            (given(Some('a'), Some('b'), Some('c')), (not_built, "web")),
        ] {
            let (reason, change) = expected;
            assert_eq!(refused(&given, &changes), (reason, change.into()));
        }

        let changes = [through("schema"), planned("api"), planned("web")];
        let given = given(Some('a'), None, None);
        assert_eq!(refused(&given, &changes), (not_built, "api".into()));
    }

    #[test]
    fn a_change_built_on_one_that_has_moved_counts_as_not_built_and_so_do_those_above_it() {
        let mut moved = planned("schema");
        implemented(&mut moved, 'c', "three");
        let mut due = through("api");
        due.commits.as_mut().unwrap().is_due_again = true;
        let changes = [moved, due, through("web")];
        let given = |api, web| {
            let changes = vec![
                sent("schema", Some('c')),
                sent("api", api),
                sent("web", web),
            ];
            verdict(ReviewFirst, changes)
        };
        given(None, None)
            .judged_on(&changes, &[], ClaimMarks::default())
            .unwrap();
        let not_built = (RefusalReason::ChangeNotImplemented, "api".to_owned());
        assert_eq!(refused(&given(Some('a'), None), &changes), not_built);
        assert_eq!(refused(&given(None, Some('a')), &changes), not_built);
    }

    #[test]
    fn a_verdict_says_something_of_every_change_and_of_no_other() {
        let changes = [through("schema"), through("api")];
        for recommendation in [Open, ReviewFirst] {
            let one = verdict(recommendation, vec![sent("schema", Some('a'))]);
            let expected = (RefusalReason::ChangeLeftOut, "api".to_owned());
            assert_eq!(refused(&one, &changes), expected);
            let keys = ["schema", "api", "web"];
            let three = keys.map(|key| sent(key, Some('a')));
            let three = verdict(recommendation, three.into());
            let expected = (RefusalReason::NoSuchChange, "web".to_owned());
            assert_eq!(refused(&three, &changes), expected);
        }
    }

    #[test]
    fn what_a_verdict_says_of_a_change_is_checked() {
        let given = |alter: &dyn Fn(&mut worker::ChangeInVerdict)| {
            let mut change = sent("api", Some('a'));
            alter(&mut change);
            match changes_in_verdict(vec![change]) {
                Err(Malformed::InChange { reason, .. }) => Err(*reason),
                other => other.map(drop),
            }
        };
        let files = |count: usize| {
            (0..count)
                .map(|number| format!("src/{number}.rs"))
                .collect()
        };
        assert_eq!(given(&|change| change.files = files(50)), Ok(()));
        let too_many = Malformed::Count {
            field: "files",
            least: 0,
            most: 50,
            found: 51,
        };
        assert_eq!(given(&|change| change.files = files(51)), Err(too_many));
        let longest = "é".repeat(512);
        let one = |file: &str| given(&|change| change.files = vec![file.into()]);
        assert_eq!(one(&longest), Ok(()));
        let field = "files";
        let too_long = Malformed::TextTooLong {
            field,
            most: 1_024,
            found: 1_025,
        };
        assert_eq!(one(&format!("{longest}a")), Err(too_long));
        assert_eq!(one("a\nb"), Err(Malformed::NotOneLine { field }));
        assert_eq!(one(" "), Err(Malformed::BlankText { field }));
        let twice = given(&|change| change.files = vec!["a".into(), "a".into()]);
        assert_eq!(twice, Err(Malformed::Twice { field }));

        let unread = given(&|change| {
            change.files = files(1);
            change.should_be_read = false;
        });
        assert_eq!(unread, Err(Malformed::NothingToRead));
        let unbuilt = given(&|change| {
            change.files = files(1);
            change.commit = None;
        });
        assert_eq!(unbuilt, Err(Malformed::NothingToRead));
        let short = given(&|change| change.commit = Some("aaaa".into()));
        assert_eq!(short, Err(Malformed::CommitId { field: "commit" }));

        assert_eq!(given(&|change| change.causes = vec![6, 4, 5]), Ok(()));
        for not_stated in [0, 1, 2, 3, 7, 8, 9, 10, 11] {
            let refused = given(&|change| change.causes = vec![4, not_stated]);
            assert_eq!(refused, Err(Malformed::CauseNotStated), "{not_stated}");
        }
        let twice = given(&|change| change.causes = vec![4, 4]);
        assert_eq!(twice, Err(Malformed::Twice { field: "causes" }));

        let of = |keys: &[&str]| {
            let changes = keys.iter().map(|key| sent(key, None));
            changes_in_verdict(changes.collect()).map(|changes| changes.len())
        };
        let field = "change";
        assert_eq!(of(&["API"]), Err(Malformed::ChangeKey { field }));
        let key = ChangeKey::try_from("api".to_owned()).unwrap();
        let reason = Malformed::Twice { field }.into();
        assert_eq!(
            of(&["api", "api"]),
            Err(Malformed::InChange { key, reason })
        );
        let keys: Vec<_> = ('a'..='m').map(String::from).collect();
        let keys: Vec<_> = keys.iter().map(String::as_str).collect();
        assert_eq!(of(&keys[..12]), Ok(12));
        for keys in [&keys[..], &[]] {
            assert!(matches!(of(keys), Err(Malformed::Count { .. })));
        }
    }

    #[test]
    fn every_word_is_read_back() {
        for &word in Cause::WORDS {
            assert_eq!(word.parse().map(Cause::as_str), Ok(word));
        }
        for &word in Recommendation::WORDS {
            assert_eq!(word.parse().map(Recommendation::as_str), Ok(word));
        }
    }
}
