use std::collections::BTreeMap;

use brig_proto::worker::{self, Refusal, RefusalReason};

use crate::{
    ChangeKey, ChangeValues, ChecksResult, CommitId, DecisionKind, Move, Recommendation,
    ReviewResult, ReviewedChange, Reviewer, RiskLevel, Stage, TaskKind,
};

const MOVES_OF_A_CHANGE: [Move; 3] = [Move::Implement, Move::Checks, Move::SelfReview];
const MOVES_AFTER_A_SEND_BACK: [Move; 2] = [Move::Implement, Move::Plan];
const MOVES_IN_THE_OPEN_STAGE: [Move; 3] = [Move::Opened, Move::Implement, Move::Plan];

/// What the last accepted implement Move on a Change left.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecordedCommits {
    /// The commit its own diff starts from.
    pub base: CommitId,
    /// The commit it ends at.
    pub head: CommitId,
    /// What tells that diff from another one.
    pub fingerprint: String,
    /// Whether the Change needs another implement Move, because its base is not the head that the
    /// one below has now, or because it is the lowest now and another was built as the
    /// lowest last.
    pub is_due_again: bool,
    /// Whether it is the lowest and the Coordinator has found its base neither on the default branch
    /// of `origin` nor at the head of a pull request of a dependency.
    pub is_base_unchecked: bool,
    /// Whether the Coordinator has looked for its base. It has not for one that was recorded before
    /// the Coordinator checked bases.
    pub was_base_looked_for: bool,
}

/// What the last accepted checks Move on a Change said.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChecksRound {
    /// The commit the checks ran on.
    pub commit: CommitId,
    /// What they said.
    pub result: ChecksResult,
    /// The number of the round, which is that of checks Moves on the Change up to this one. It
    /// starts at 1 again after a send-back.
    pub round: u32,
    /// Whether the Task was sent back since.
    pub is_before_send_back: bool,
}

/// What a reviewer said last of a Change.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Review {
    /// The result.
    pub result: ReviewResult,
    /// The number of the round it came in.
    pub round: u32,
    /// The fingerprint of the diff it is about.
    pub fingerprint: String,
    /// What was declared about the Change then, without the Judgement Calls.
    pub values: ChangeValues,
}

/// How far a Change has come, by all that the Coordinator holds of it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChangeProgress {
    /// Its key.
    pub key: ChangeKey,
    /// What is declared about it.
    pub values: ChangeValues,
    /// Whether a Watched Path matched a file of it in any implement Move.
    pub is_watched: bool,
    /// What its last implement Move left. None before the first.
    pub commits: Option<RecordedCommits>,
    /// What its last checks Move said. None before the first.
    pub checks: Option<ChecksRound>,
    /// What each reviewer said last.
    pub reviews: BTreeMap<Reviewer, Review>,
}

impl ChangeProgress {
    /// The Stage it is at by itself. None once it is through.
    #[must_use]
    pub fn stage(&self) -> Option<Stage> {
        if !self.is_implemented() {
            Some(Stage::Implement)
        } else if !self.has_passed_checks() {
            Some(Stage::Checks)
        } else if !self.has_passed_reviews() {
            Some(Stage::SelfReview)
        } else {
            None
        }
    }

    /// The Moves the Coordinator accepts on it.
    #[must_use]
    pub fn accepted_next(&self) -> &'static [Move] {
        match self.stage() {
            Some(Stage::Implement) => &[Move::Implement],
            Some(Stage::Checks) => &[Move::Implement, Move::Checks],
            _ => &MOVES_OF_A_CHANGE,
        }
    }

    /// The number of its last round. None before the first, and before the first after a send-back.
    #[must_use]
    pub fn round(&self) -> Option<u32> {
        let checks = self.checks.as_ref();
        let checks = checks.filter(|checks| !checks.is_before_send_back);
        checks.map(|checks| checks.round)
    }

    /// The reviewers a Self-review of it needs.
    #[must_use]
    pub fn required_reviews(&self) -> Vec<Reviewer> {
        let values = &self.values;
        let has_an_area =
            !values.sensitive_areas.is_empty() || !values.custom_sensitive_areas.is_empty();
        let needs_security =
            values.risk_level >= RiskLevel::Medium || has_an_area || self.is_watched;
        [
            (Reviewer::Code, true),
            (Reviewer::Security, needs_security),
            (Reviewer::Interface, values.touches_interface),
        ]
        .into_iter()
        .filter_map(|(reviewer, is_required)| is_required.then_some(reviewer))
        .collect()
    }

    /// Whether what its last checks Move said is about the head it has now.
    #[must_use]
    pub fn are_checks_current(&self) -> bool {
        let head = self.commits.as_ref().map(|commits| &commits.head);
        head.is_some() && head == self.checks.as_ref().map(|checks| &checks.commit)
    }

    /// Whether a review still counts: its diff is the one that was reviewed, and nothing was
    /// declared since that asks for another Self-review.
    #[must_use]
    pub fn is_current(&self, review: &Review) -> bool {
        let commits = self.commits.as_ref();
        commits.is_some_and(|commits| commits.fingerprint == review.fingerprint)
            && review.values == self.values.without_judgement_calls()
    }

    /// Whether these results are the last ones of their reviewers and all still count, so that the
    /// same Self-review made again has nothing to add.
    #[must_use]
    pub fn still_counts(&self, reviewed: &ReviewedChange) -> bool {
        reviewed.reviews.keys().all(|reviewer| {
            let review = self.reviews.get(reviewer);
            review.is_some_and(|review| self.is_current(review))
        })
    }

    /// Whether a checks Move or a Verdict on this commit may be accepted.
    pub fn takes_commit(&self, commit: &CommitId) -> Result<(), Box<Refusal>> {
        let commits = self.implemented()?;
        if commits.head != *commit {
            let refusal = Refusal::from(RefusalReason::CommitNotTheHead);
            return Err(refusal.naming("commit").of_change(self.key.as_str()).into());
        }
        Ok(())
    }

    /// Whether a Self-review Move with results of these reviewers may be accepted. Gives the
    /// commits it is about and the number of the round it is in.
    pub fn takes_reviews_of(
        &self,
        given: impl Fn(Reviewer) -> bool,
    ) -> Result<(&RecordedCommits, u32), Box<Refusal>> {
        let commits = self.implemented()?;
        let checks = self.checks.as_ref().filter(|_| self.has_passed_checks());
        let checks = checks.ok_or_else(|| self.refused(RefusalReason::ChecksNotPassed))?;
        let missing = self.required_reviews().into_iter();
        let missing: Vec<_> = missing.filter(|&reviewer| !given(reviewer)).collect();
        if !missing.is_empty() {
            let missing = missing.into_iter().map(worker::Reviewer::from);
            let refusal = self.refused(RefusalReason::ReviewMissing);
            return Err(refusal.without_reviews(missing).into());
        }
        Ok((commits, checks.round))
    }

    fn refused(&self, reason: RefusalReason) -> Refusal {
        Refusal::from(reason).of_change(self.key.as_str())
    }

    fn implemented(&self) -> Result<&RecordedCommits, Box<Refusal>> {
        let commits = self.commits.as_ref();
        commits
            .filter(|commits| !commits.is_due_again)
            .ok_or_else(|| self.refused(RefusalReason::ChangeNotImplemented).into())
    }

    /// Whether it has an implement Move on what is below it now.
    #[must_use]
    pub fn is_implemented(&self) -> bool {
        self.implemented().is_ok()
    }

    fn has_passed_checks(&self) -> bool {
        let result = self.checks.as_ref().map(|checks| checks.result);
        self.are_checks_current() && result != Some(ChecksResult::Fail)
    }

    fn has_passed_reviews(&self) -> bool {
        self.required_reviews().into_iter().all(|reviewer| {
            let review = self.reviews.get(&reviewer);
            review.is_some_and(|review| {
                self.is_current(review) && review.result != ReviewResult::Changes
            })
        })
    }
}

/// A Verdict that was the last Move accepted, as it stands now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LastVerdict {
    /// What it recommended.
    pub recommendation: Recommendation,
    /// What the Operator answered to it. None while there is no answer.
    pub answer: Option<DecisionKind>,
}

/// Where a claimed Task stands, worked out from what the Coordinator holds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Progress {
    /// The Stage it shows. None while it waits for the Operator's review.
    pub stage: Option<Stage>,
    /// The Change that Stage is about. None when it is about the whole Task.
    pub change: Option<ChangeKey>,
    /// The number of that Change's last round. None before the first.
    pub round: Option<u32>,
    /// The Moves the Coordinator accepts next, on whichever Change.
    pub accepted_next: Vec<Move>,
    /// Whether the Task was sent back and no Move was accepted since.
    pub is_sent_back: bool,
}

impl Progress {
    /// Where a Task of this kind stands after the last Move accepted under its Claim and how that
    /// Move stands if it was a Verdict, with the Changes of its plan, the lowest first. None
    /// when that Move completed it.
    #[must_use]
    pub fn of(
        kind: TaskKind,
        last: Option<Move>,
        verdict: Option<LastVerdict>,
        changes: &[ChangeProgress],
    ) -> Option<Self> {
        let of_the_task = |stage, accepted_next: &[Move]| Self {
            stage: Some(stage),
            change: None,
            round: None,
            accepted_next: accepted_next.into(),
            is_sent_back: false,
        };
        match (kind, last) {
            (_, None) => Some(of_the_task(Stage::Plan, &[Move::Plan])),
            (_, Some(Move::Report | Move::Opened)) => None,
            (TaskKind::Report, Some(_)) => Some(of_the_task(Stage::Investigate, &[Move::Report])),
            (TaskKind::PullRequest, Some(_)) => {
                if let Some(verdict) = verdict {
                    return Some(match (verdict.answer, verdict.recommendation) {
                        (Some(DecisionKind::SendBack), _) => Self {
                            is_sent_back: true,
                            ..of_the_task(Stage::Implement, &MOVES_AFTER_A_SEND_BACK)
                        },
                        (Some(DecisionKind::Approve), _) | (_, Recommendation::Open) => {
                            of_the_task(Stage::Open, &MOVES_IN_THE_OPEN_STAGE)
                        }
                        (_, Recommendation::ReviewFirst) => Self {
                            stage: None,
                            ..of_the_task(Stage::Verdict, &[])
                        },
                    });
                }
                let mut accepted_next = MOVES_OF_A_CHANGE.to_vec();
                accepted_next.retain(|next| {
                    let mut changes = changes.iter();
                    changes.any(|change| change.accepted_next().contains(next))
                });
                let mut stages = changes
                    .iter()
                    .filter_map(|change| Some((change, change.stage()?)));
                let lowest = stages.next();
                if lowest.is_none_or(|(change, _)| change.is_implemented()) {
                    accepted_next.push(Move::Verdict);
                }
                if accepted_next.contains(&Move::Implement) {
                    accepted_next.push(Move::Plan);
                }
                Some(match lowest {
                    None => of_the_task(Stage::Verdict, &accepted_next),
                    Some((lowest, stage)) => Self {
                        stage: Some(stage),
                        change: Some(lowest.key.clone()),
                        round: lowest.round(),
                        accepted_next,
                        is_sent_back: false,
                    },
                })
            }
        }
    }

    /// Whether the Task waits for the Operator's review, which its Verdict asked for.
    #[must_use]
    pub fn waits_for_review(&self) -> bool {
        self.stage.is_none()
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::SensitiveArea;

    fn commit(digit: char) -> CommitId {
        digit.to_string().repeat(40).parse().unwrap()
    }

    pub fn planned(key: &str) -> ChangeProgress {
        ChangeProgress {
            key: key.to_owned().try_into().unwrap(),
            values: ChangeValues {
                risk_level: RiskLevel::Low,
                sensitive_areas: [].into(),
                custom_sensitive_areas: [].into(),
                judgement_calls: vec![],
                touches_interface: false,
            },
            is_watched: false,
            commits: None,
            checks: None,
            reviews: BTreeMap::new(),
        }
    }

    pub fn implemented(change: &mut ChangeProgress, head: char, fingerprint: &str) {
        change.commits = Some(RecordedCommits {
            base: commit('0'),
            head: commit(head),
            fingerprint: fingerprint.into(),
            is_due_again: false,
            is_base_unchecked: false,
            was_base_looked_for: true,
        });
    }

    pub fn checked(change: &mut ChangeProgress, head: char, result: ChecksResult) {
        change.checks = Some(ChecksRound {
            commit: commit(head),
            result,
            round: change.round().unwrap_or(0) + 1,
            is_before_send_back: false,
        });
    }

    pub fn reviewed(change: &mut ChangeProgress, reviewer: Reviewer, result: ReviewResult) {
        let review = Review {
            result,
            round: change.round().unwrap(),
            fingerprint: change.commits.as_ref().unwrap().fingerprint.clone(),
            values: change.values.without_judgement_calls(),
        };
        change.reviews.insert(reviewer, review);
    }

    pub fn through(key: &str) -> ChangeProgress {
        let mut change = planned(key);
        implemented(&mut change, 'a', "one");
        checked(&mut change, 'a', ChecksResult::Pass);
        reviewed(&mut change, Reviewer::Code, ReviewResult::Pass);
        assert_eq!(change.stage(), None);
        change
    }

    #[test]
    fn a_report_task_goes_from_plan_to_investigate_to_complete() {
        let stage = |last| {
            let progress = Progress::of(TaskKind::Report, last, None, &[])?;
            Some((progress.stage?, progress.accepted_next))
        };
        assert_eq!(stage(None), Some((Stage::Plan, vec![Move::Plan])));
        let investigate = Some((Stage::Investigate, vec![Move::Report]));
        assert_eq!(stage(Some(Move::Plan)), investigate);
        assert_eq!(stage(Some(Move::Report)), None);
    }

    #[test]
    fn a_change_goes_from_implement_to_checks_to_self_review_to_through() {
        let mut change = planned("api");
        assert_eq!(change.stage(), Some(Stage::Implement));
        assert_eq!(change.accepted_next(), [Move::Implement]);
        implemented(&mut change, 'a', "one");
        assert_eq!(change.stage(), Some(Stage::Checks));
        assert_eq!(change.accepted_next(), [Move::Implement, Move::Checks]);
        checked(&mut change, 'a', ChecksResult::Fail);
        assert_eq!(change.stage(), Some(Stage::Checks));
        for result in [ChecksResult::Pass, ChecksResult::NoneFound] {
            checked(&mut change, 'a', result);
            assert_eq!(change.stage(), Some(Stage::SelfReview));
        }
        assert_eq!(change.accepted_next(), MOVES_OF_A_CHANGE);
        reviewed(&mut change, Reviewer::Code, ReviewResult::Changes);
        assert_eq!(change.stage(), Some(Stage::SelfReview));
        reviewed(&mut change, Reviewer::Code, ReviewResult::Pass);
        assert_eq!(change.stage(), None);
        assert_eq!(change.round(), Some(3));
        assert_eq!(change.accepted_next(), MOVES_OF_A_CHANGE);
    }

    #[test]
    fn checks_are_of_a_commit_and_reviews_are_of_a_diff() {
        let mut change = through("api");
        implemented(&mut change, 'b', "one");
        assert_eq!(change.stage(), Some(Stage::Checks));
        checked(&mut change, 'b', ChecksResult::Pass);
        assert_eq!(change.stage(), None);
        implemented(&mut change, 'c', "two");
        checked(&mut change, 'c', ChecksResult::Pass);
        assert_eq!(change.stage(), Some(Stage::SelfReview));
        change.commits.as_mut().unwrap().is_due_again = true;
        assert_eq!(change.stage(), Some(Stage::Implement));
    }

    #[test]
    fn each_reviewer_is_required_for_its_own_reasons() {
        use Reviewer::{Code, Interface, Security};
        let required = |change: &dyn Fn(&mut ChangeProgress)| {
            let mut progress = planned("api");
            change(&mut progress);
            progress.required_reviews()
        };
        assert_eq!(required(&|_| ()), [Code]);
        let security: [&dyn Fn(&mut ChangeProgress); 5] = [
            &|change| change.values.risk_level = RiskLevel::Medium,
            &|change| change.values.risk_level = RiskLevel::High,
            &|change| change.values.sensitive_areas = [SensitiveArea::Money].into(),
            &|change| change.values.custom_sensitive_areas = ["tax-rules".into()].into(),
            &|change| change.is_watched = true,
        ];
        for security in security {
            assert_eq!(required(security), [Code, Security]);
        }
        let interface = required(&|change| change.values.touches_interface = true);
        assert_eq!(interface, [Code, Interface]);
    }

    #[test]
    fn a_change_is_through_when_every_required_review_passes() {
        let mut change = planned("api");
        change.values.risk_level = RiskLevel::High;
        change.values.touches_interface = true;
        implemented(&mut change, 'a', "one");
        checked(&mut change, 'a', ChecksResult::Pass);
        reviewed(&mut change, Reviewer::Code, ReviewResult::Pass);
        reviewed(&mut change, Reviewer::Security, ReviewResult::Pass);
        assert_eq!(change.stage(), Some(Stage::SelfReview));
        reviewed(&mut change, Reviewer::Interface, ReviewResult::CouldNotRun);
        assert_eq!(change.stage(), None);
        reviewed(&mut change, Reviewer::Security, ReviewResult::Changes);
        assert_eq!(change.stage(), Some(Stage::SelfReview));
    }

    #[test]
    fn a_self_review_is_due_again_when_what_it_rests_on_was_added_to() {
        let mut change = through("api");
        change.values.judgement_calls = vec![crate::JudgementCall {
            kind: crate::JudgementCallKind::Design,
            chosen: "Two".into(),
            rejected: "One".into(),
        }];
        assert_eq!(change.stage(), None);
        change.values.risk_level = RiskLevel::Medium;
        reviewed(&mut change, Reviewer::Code, ReviewResult::Pass);
        reviewed(&mut change, Reviewer::Security, ReviewResult::Pass);
        assert_eq!(change.stage(), None);
        let raise: [&dyn Fn(&mut ChangeValues); 4] = [
            &|values| values.risk_level = RiskLevel::High,
            &|values| values.sensitive_areas = [SensitiveArea::Money].into(),
            &|values| values.custom_sensitive_areas = ["tax-rules".into()].into(),
            &|values| values.touches_interface = true,
        ];
        for raise in raise {
            let mut change = change.clone();
            raise(&mut change.values);
            assert_eq!(change.stage(), Some(Stage::SelfReview));
            assert!(!change.is_current(&change.reviews[&Reviewer::Code]));
        }
        let mut change = through("api");
        change.is_watched = true;
        assert_eq!(change.stage(), Some(Stage::SelfReview));
        assert!(change.is_current(&change.reviews[&Reviewer::Code]));
    }

    #[test]
    fn a_revised_plan_is_accepted_whenever_an_implement_move_is() {
        let accepted = |kind, last, recommendation, changes: &[ChangeProgress]| {
            let progress = Progress::of(kind, last, recommendation, changes).unwrap();
            [Move::Implement, Move::Plan].map(|each| progress.accepted_next.contains(&each))
        };
        let mut built = planned("api");
        implemented(&mut built, 'b', "two");
        for change in [planned("api"), built, through("api")] {
            let changes = [change];
            for last in [Move::Plan, Move::Implement, Move::Checks, Move::SelfReview] {
                let after = accepted(TaskKind::PullRequest, Some(last), None, &changes);
                assert_eq!(after, [true, true]);
            }
            for given in [Recommendation::Open, Recommendation::ReviewFirst] {
                let last = Some(Move::Verdict);
                for (answer, expected) in [
                    (None, given == Recommendation::Open),
                    (Some(DecisionKind::Approve), true),
                    (Some(DecisionKind::SendBack), true),
                ] {
                    let verdict = Some(LastVerdict {
                        recommendation: given,
                        answer,
                    });
                    let after = accepted(TaskKind::PullRequest, last, verdict, &changes);
                    assert_eq!(after, [expected; 2]);
                }
            }
        }
        let report = accepted(TaskKind::Report, Some(Move::Plan), None, &[]);
        assert_eq!(report, [false, false]);
    }

    #[test]
    fn a_task_shows_its_lowest_change_that_is_not_through() {
        let last = Some(Move::Checks);
        let shown = |changes: &[ChangeProgress]| {
            let progress = Progress::of(TaskKind::PullRequest, last, None, changes).unwrap();
            let change = progress.change.map(|key| key.to_string());
            (progress.stage.unwrap(), change, progress.round)
        };
        let mut below = planned("schema");
        implemented(&mut below, 'a', "one");
        let mut above = planned("api");
        implemented(&mut above, 'b', "two");
        checked(&mut above, 'b', ChecksResult::Fail);
        let changes = [below, above.clone(), planned("web")];
        let expected = (Stage::Checks, Some("schema".into()), None);
        assert_eq!(shown(&changes), expected);
        let expected = (Stage::Checks, Some("api".into()), Some(1));
        assert_eq!(shown(&[through("schema"), above.clone()]), expected);
        let expected = (Stage::Implement, Some("web".into()), None);
        assert_eq!(shown(&[through("schema"), planned("web")]), expected);
        let verdict = (Stage::Verdict, None, None);
        assert_eq!(shown(&[through("schema"), through("api")]), verdict);

        let progress = Progress::of(TaskKind::PullRequest, last, None, &changes).unwrap();
        assert_eq!(
            progress.accepted_next,
            [Move::Implement, Move::Checks, Move::Verdict, Move::Plan],
            "a Move that any Change takes is accepted"
        );
        let progress = Progress::of(TaskKind::PullRequest, None, None, &[]).unwrap();
        assert_eq!(progress.stage, Some(Stage::Plan));
        assert_eq!(progress.accepted_next, [Move::Plan]);
    }

    #[test]
    fn a_verdict_is_accepted_next_once_the_lowest_change_not_through_is_implemented() {
        let mut built = planned("api");
        implemented(&mut built, 'b', "two");
        for (changes, expected) in [
            (vec![planned("schema"), planned("api")], false),
            (vec![through("schema"), planned("api")], false),
            (vec![built.clone(), planned("web")], true),
            (vec![through("schema"), built], true),
            (vec![through("schema"), through("api")], true),
        ] {
            let last = Some(Move::Implement);
            let progress = Progress::of(TaskKind::PullRequest, last, None, &changes).unwrap();
            let is_accepted = progress.accepted_next.contains(&Move::Verdict);
            assert_eq!(is_accepted, expected, "{:?}", progress.change);
        }
    }

    #[test]
    fn after_a_verdict_a_task_takes_its_pull_requests_or_is_revised_or_waits_and_takes_no_move() {
        use Recommendation::{Open, ReviewFirst};
        let changes = [through("schema"), planned("api")];
        let approved = Some(DecisionKind::Approve);
        let in_the_open_stage = vec![Move::Opened, Move::Implement, Move::Plan];
        for (recommendation, answer, stage, accepted_next) in [
            (Open, None, Some(Stage::Open), in_the_open_stage.clone()),
            (ReviewFirst, None, None, vec![]),
            (ReviewFirst, approved, Some(Stage::Open), in_the_open_stage),
        ] {
            let (kind, last) = (TaskKind::PullRequest, Some(Move::Verdict));
            let verdict = LastVerdict {
                recommendation,
                answer,
            };
            let progress = Progress::of(kind, last, Some(verdict), &changes);
            let progress = progress.unwrap();
            assert_eq!(progress.waits_for_review(), stage.is_none());
            let expected = Progress {
                stage,
                change: None,
                round: None,
                accepted_next,
                is_sent_back: false,
            };
            assert_eq!(progress, expected);
            let last = Some(Move::Opened);
            assert_eq!(Progress::of(kind, last, None, &changes), None);
        }
    }

    #[test]
    fn a_task_that_was_sent_back_is_at_implement_until_a_move_is_accepted() {
        let verdict = LastVerdict {
            recommendation: Recommendation::ReviewFirst,
            answer: Some(DecisionKind::SendBack),
        };
        let kind = TaskKind::PullRequest;
        let mut changes = [through("schema"), planned("api")];
        let sent_back = Progress::of(kind, Some(Move::Verdict), Some(verdict), &changes);
        let expected = Progress {
            stage: Some(Stage::Implement),
            change: None,
            round: None,
            accepted_next: vec![Move::Implement, Move::Plan],
            is_sent_back: true,
        };
        assert_eq!(sent_back, Some(expected));
        implemented(&mut changes[1], 'b', "two");
        let taken_up = Progress::of(kind, Some(Move::Implement), None, &changes).unwrap();
        assert!(!taken_up.is_sent_back);
        assert_eq!(taken_up.stage, Some(Stage::Checks));
        assert_eq!(taken_up.change, Some(changes[1].key.clone()));
    }

    #[test]
    fn a_send_back_starts_the_rounds_again_and_leaves_what_was_said() {
        let mut change = through("api");
        checked(&mut change, 'a', ChecksResult::Pass);
        assert_eq!(change.round(), Some(2));
        change.checks.as_mut().unwrap().is_before_send_back = true;
        assert_eq!(change.round(), None);
        assert_eq!(change.stage(), None);
        let (_, round) = change.takes_reviews_of(|_| true).unwrap();
        assert_eq!(round, 2);
        checked(&mut change, 'a', ChecksResult::Fail);
        assert_eq!(change.round(), Some(1));
    }

    #[test]
    fn a_move_that_skips_a_stage_of_its_change_is_refused() {
        let reason = |refused: Result<(), Box<Refusal>>| {
            let refusal = refused.unwrap_err();
            assert_eq!(refusal.change(), "api");
            (refusal.reason(), refusal.missing_reviews().collect())
        };
        let all = |_| true;
        let mut change = planned("api");
        let not_implemented = (RefusalReason::ChangeNotImplemented, vec![]);
        let checks = |change: &ChangeProgress, head| change.takes_commit(&commit(head));
        assert_eq!(reason(checks(&change, 'a')), not_implemented);
        let review = |change: &ChangeProgress, given: &dyn Fn(Reviewer) -> bool| {
            change.takes_reviews_of(given).map(drop)
        };
        assert_eq!(reason(review(&change, &all)), not_implemented);
        implemented(&mut change, 'a', "one");
        assert_eq!(checks(&change, 'a'), Ok(()));
        let not_the_head = (RefusalReason::CommitNotTheHead, vec![]);
        assert_eq!(reason(checks(&change, 'b')), not_the_head);

        let not_passed = (RefusalReason::ChecksNotPassed, vec![]);
        assert_eq!(reason(review(&change, &all)), not_passed);
        checked(&mut change, 'a', ChecksResult::Fail);
        assert_eq!(reason(review(&change, &all)), not_passed);
        checked(&mut change, 'a', ChecksResult::Pass);
        assert_eq!(review(&change, &all), Ok(()));
        change.values.risk_level = RiskLevel::Medium;
        change.values.touches_interface = true;
        let missing = vec![worker::Reviewer::Security, worker::Reviewer::Interface];
        assert_eq!(
            reason(review(&change, &|given| given == Reviewer::Code)),
            (RefusalReason::ReviewMissing, missing)
        );

        change.commits.as_mut().unwrap().is_due_again = true;
        assert_eq!(reason(checks(&change, 'a')), not_implemented);
        assert_eq!(reason(review(&change, &all)), not_implemented);
    }
}
