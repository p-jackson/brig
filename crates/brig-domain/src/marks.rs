use std::collections::BTreeMap;

use crate::{ChangeProgress, ChecksResult, Progress, ReviewResult, Reviewer};

/// What a mark on a claimed Task is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Examination {
    /// The repository's own checks.
    Checks,
    /// One of the reviews of a Self-review.
    Review(Reviewer),
}

/// What came of it, the most reassuring first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Outcome {
    /// It passed.
    Passed,
    /// The repository has no checks, which counts as passed.
    NoneFound,
    /// The review could not be done, which counts as passed.
    CouldNotRun,
    /// It has no result that still counts.
    Missing,
    /// It did not pass.
    NotPassed,
}

impl Progress {
    /// What the checks and the reviews came to. While the Stage is about one Change these are the
    /// results that still count for that one. Otherwise they are those of every Change, given all
    /// that the plan has now, and the worst of each wins. None straight after a send-back.
    #[must_use]
    pub fn marks(&self, changes: &[ChangeProgress]) -> BTreeMap<Examination, Outcome> {
        let mut marks = BTreeMap::new();
        if self.is_sent_back {
            return marks;
        }
        let of_one = self.change.as_ref();
        let is_shown = |change: &&ChangeProgress| of_one.is_none_or(|key| change.key == *key);
        for change in changes.iter().filter(is_shown) {
            for (examination, outcome) in change.outcomes() {
                let worst = marks.entry(examination).or_insert(outcome);
                *worst = outcome.max(*worst);
            }
        }
        if of_one.is_some() {
            marks.retain(|_, outcome| *outcome != Outcome::Missing);
        }
        marks
    }
}

impl ChangeProgress {
    /// What its checks and its reviews came to, as far as they still count. A review it does not
    /// need is left out when it was never done or its last result is a pass, even an old one. One
    /// that did not pass stays until it is done again, as missing once it no longer counts.
    #[must_use]
    pub fn outcomes(&self) -> BTreeMap<Examination, Outcome> {
        let is_built = self.is_implemented();
        let checks = self.checks.as_ref();
        let checks = checks.filter(|_| is_built && self.are_checks_current());
        let outcome = checks.map_or(Outcome::Missing, |checks| checks.result.into());
        let mut outcomes = BTreeMap::from([(Examination::Checks, outcome)]);
        let required = self.required_reviews();
        for reviewer in [Reviewer::Code, Reviewer::Security, Reviewer::Interface] {
            let last = self.reviews.get(&reviewer);
            let review = last.filter(|review| is_built && self.is_current(review));
            let outcome = review.map_or(Outcome::Missing, |review| review.result.into());
            let has_passed = last.is_none_or(|last| last.result == ReviewResult::Pass);
            if required.contains(&reviewer) || !has_passed {
                outcomes.insert(Examination::Review(reviewer), outcome);
            }
        }
        outcomes
    }
}

impl From<ChecksResult> for Outcome {
    fn from(result: ChecksResult) -> Self {
        match result {
            ChecksResult::Pass => Self::Passed,
            ChecksResult::NoneFound => Self::NoneFound,
            ChecksResult::Fail => Self::NotPassed,
        }
    }
}

impl From<ReviewResult> for Outcome {
    fn from(result: ReviewResult) -> Self {
        match result {
            ReviewResult::Pass => Self::Passed,
            ReviewResult::CouldNotRun => Self::CouldNotRun,
            ReviewResult::Changes => Self::NotPassed,
        }
    }
}

#[cfg(test)]
mod tests {
    use std::slice;

    use super::*;
    use crate::progress::tests::{checked, implemented, planned, reviewed, through};
    use crate::{DecisionKind, LastVerdict, Move, Recommendation, RiskLevel, TaskKind};
    use Examination::{Checks, Review};
    use Outcome::{CouldNotRun, Missing, NoneFound, NotPassed, Passed};

    const CODE: Examination = Review(Reviewer::Code);
    const SECURITY: Examination = Review(Reviewer::Security);
    const INTERFACE: Examination = Review(Reviewer::Interface);

    fn marks(last: Move, changes: &[ChangeProgress]) -> Vec<(Examination, Outcome)> {
        let progress = Progress::of(TaskKind::PullRequest, Some(last), None, changes);
        progress.unwrap().marks(changes).into_iter().collect()
    }

    fn after_a_verdict(
        recommendation: Recommendation,
        answer: Option<DecisionKind>,
        changes: &[ChangeProgress],
    ) -> Vec<(Examination, Outcome)> {
        let verdict = LastVerdict {
            recommendation,
            answer,
        };
        let last = Some(Move::Verdict);
        let progress = Progress::of(TaskKind::PullRequest, last, Some(verdict), changes);
        progress.unwrap().marks(changes).into_iter().collect()
    }

    #[test]
    fn a_result_counts_until_the_change_has_another_commit() {
        let mut change = planned("api");
        let shown = |change: &ChangeProgress| marks(Move::Plan, slice::from_ref(change));
        assert_eq!(shown(&change), []);
        implemented(&mut change, 'a', "one");
        assert_eq!(shown(&change), []);
        checked(&mut change, 'a', ChecksResult::Fail);
        assert_eq!(shown(&change), [(Checks, NotPassed)]);
        checked(&mut change, 'a', ChecksResult::NoneFound);
        assert_eq!(shown(&change), [(Checks, NoneFound)]);
        reviewed(&mut change, Reviewer::Code, ReviewResult::Changes);
        assert_eq!(shown(&change), [(Checks, NoneFound), (CODE, NotPassed)]);

        implemented(&mut change, 'b', "one");
        assert_eq!(shown(&change), [(CODE, NotPassed)], "the diff is the same");
        implemented(&mut change, 'c', "two");
        assert_eq!(shown(&change), []);
        checked(&mut change, 'c', ChecksResult::Pass);
        assert_eq!(shown(&change), [(Checks, Passed)]);
        reviewed(&mut change, Reviewer::Code, ReviewResult::Changes);
        change.commits.as_mut().unwrap().is_due_again = true;
        assert_eq!(shown(&change), [], "it has to be built again");
    }

    #[test]
    fn a_review_stops_counting_when_more_is_declared() {
        let mut change = through("api");
        change.values.touches_interface = true;
        assert_eq!(
            marks(Move::SelfReview, &[change.clone()]),
            [(Checks, Passed)]
        );
        reviewed(&mut change, Reviewer::Code, ReviewResult::Changes);
        reviewed(&mut change, Reviewer::Interface, ReviewResult::CouldNotRun);
        let expected = [
            (Checks, Passed),
            (CODE, NotPassed),
            (INTERFACE, CouldNotRun),
        ];
        assert_eq!(marks(Move::SelfReview, &[change]), expected);
    }

    #[test]
    fn a_review_that_is_not_needed_is_marked_until_it_has_passed() {
        let mut change = through("api");
        reviewed(&mut change, Reviewer::Security, ReviewResult::Pass);
        let expected = [(Checks, Passed), (CODE, Passed)];
        assert_eq!(change.outcomes(), expected.into());
        reviewed(&mut change, Reviewer::Security, ReviewResult::Changes);
        let failed = [(Checks, Passed), (CODE, Passed), (SECURITY, NotPassed)];
        assert_eq!(change.outcomes(), failed.into());
        implemented(&mut change, 'c', "two");
        checked(&mut change, 'c', ChecksResult::Pass);
        reviewed(&mut change, Reviewer::Code, ReviewResult::Pass);
        let old = [(Checks, Passed), (CODE, Passed), (SECURITY, Missing)];
        assert_eq!(change.outcomes(), old.into());
        assert_eq!(change.stage(), None);
        reviewed(&mut change, Reviewer::Security, ReviewResult::Pass);
        assert_eq!(change.outcomes(), expected.into());
        implemented(&mut change, 'd', "three");
        checked(&mut change, 'd', ChecksResult::Pass);
        reviewed(&mut change, Reviewer::Code, ReviewResult::Pass);
        assert_eq!(change.outcomes(), expected.into());
    }

    #[test]
    fn only_the_change_the_stage_is_about_is_marked_until_a_verdict_is_due() {
        let mut failing = planned("web");
        implemented(&mut failing, 'b', "two");
        checked(&mut failing, 'b', ChecksResult::Fail);
        let mut lowest = planned("api");
        implemented(&mut lowest, 'a', "one");
        let changes = [lowest, failing.clone()];
        assert_eq!(marks(Move::Checks, &changes), []);
        let changes = [through("api"), failing];
        assert_eq!(marks(Move::Checks, &changes), [(Checks, NotPassed)]);
        let changes = [through("api"), through("web")];
        let expected = [(Checks, Passed), (CODE, Passed)];
        assert_eq!(marks(Move::SelfReview, &changes), expected);
    }

    #[test]
    fn a_waiting_task_is_marked_for_every_change_and_the_worst_wins() {
        let waiting = |changes: &[_]| after_a_verdict(Recommendation::ReviewFirst, None, changes);
        let all_passed = [(Checks, Passed), (CODE, Passed)];
        assert_eq!(waiting(&[through("api"), through("web")]), all_passed);

        let mut failing = through("web");
        checked(&mut failing, 'a', ChecksResult::Fail);
        for changes in [
            [through("api"), failing.clone()],
            [failing.clone(), through("api")],
        ] {
            assert_eq!(waiting(&changes), [(Checks, NotPassed), (CODE, Passed)]);
        }
        let mut unbuilt = planned("docs");
        unbuilt.values.risk_level = RiskLevel::High;
        let expected = [(Checks, Missing), (CODE, Missing), (SECURITY, Missing)];
        assert_eq!(waiting(&[through("api"), unbuilt.clone()]), expected);
        let expected = [(Checks, NotPassed), (CODE, Missing), (SECURITY, Missing)];
        assert_eq!(waiting(&[through("api"), failing, unbuilt]), expected);
    }

    #[test]
    fn the_least_reassuring_result_of_every_change_is_the_one_marked() {
        let looked_at = |checks, interface| {
            let mut change = through("api");
            change.values.touches_interface = true;
            checked(&mut change, 'a', checks);
            reviewed(&mut change, Reviewer::Code, ReviewResult::Pass);
            reviewed(&mut change, Reviewer::Interface, interface);
            change
        };
        let of = |changes: &[_]| after_a_verdict(Recommendation::ReviewFirst, None, changes);
        let good = looked_at(ChecksResult::Pass, ReviewResult::Pass);
        let not_done = looked_at(ChecksResult::NoneFound, ReviewResult::CouldNotRun);
        let bad = looked_at(ChecksResult::Fail, ReviewResult::Changes);
        let mut unbuilt = planned("web");
        unbuilt.values.touches_interface = true;
        for (changes, checks, interface) in [
            (vec![&good], Passed, Passed),
            (vec![&not_done, &good], NoneFound, CouldNotRun),
            (vec![&good, &not_done], NoneFound, CouldNotRun),
            (vec![&not_done, &unbuilt], Missing, Missing),
            (vec![&bad, &unbuilt, &not_done], NotPassed, NotPassed),
        ] {
            let changes: Vec<_> = changes.into_iter().cloned().collect();
            let marks = of(&changes);
            assert_eq!(marks.first(), Some(&(Checks, checks)));
            assert_eq!(marks.last(), Some(&(INTERFACE, interface)));
        }
        assert!(CouldNotRun > NoneFound);
    }

    #[test]
    fn a_task_that_opens_is_marked_for_every_change_and_one_sent_back_for_none() {
        let changes = [through("api"), through("web")];
        let expected = [(Checks, Passed), (CODE, Passed)];
        let opening = after_a_verdict(Recommendation::Open, None, &changes);
        assert_eq!(opening, expected);
        let answered =
            |answer| after_a_verdict(Recommendation::ReviewFirst, Some(answer), &changes);
        assert_eq!(answered(DecisionKind::Approve), expected);
        assert_eq!(answered(DecisionKind::SendBack), []);
    }

    #[test]
    fn a_task_with_no_changes_has_no_marks() {
        for (kind, last) in [
            (TaskKind::PullRequest, None),
            (TaskKind::Report, None),
            (TaskKind::Report, Some(Move::Plan)),
        ] {
            let progress = Progress::of(kind, last, None, &[]).unwrap();
            assert!(progress.marks(&[]).is_empty());
        }
    }
}
